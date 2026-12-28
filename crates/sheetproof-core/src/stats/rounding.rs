//! 明确舍入与容差策略（X1-09）。
//! 严格使用无浮点精确十进制运算；区分逐行与汇总后舍入、精度、方式与容差，结果始终保留原始差额。
//! 旧模板缺省配置一律默认严格模式（`Strict`，容差为 0）。
use super::Reason;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RoundingStage {
    #[default]
    AfterSum,
    PerRow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RoundingMethod {
    #[default]
    Strict,
    HalfUp,
    HalfEven,
    Floor,
    Ceil,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundingPolicy {
    pub stage: RoundingStage,
    pub precision: u32,
    pub method: RoundingMethod,
    pub tolerance: i128,
}

impl Default for RoundingPolicy {
    fn default() -> Self {
        Self::strict(2)
    }
}

impl RoundingPolicy {
    pub const fn strict(precision: u32) -> Self {
        Self {
            stage: RoundingStage::AfterSum,
            precision,
            method: RoundingMethod::Strict,
            tolerance: 0,
        }
    }

    pub fn validate(&self) -> Result<(), Reason> {
        if self.precision > 12 || self.tolerance < 0 {
            return Err(Reason::Unsupported);
        }
        if self.method == RoundingMethod::Strict && self.tolerance != 0 {
            return Err(Reason::Unsupported);
        }
        Ok(())
    }
}

/// 精确十进制数：`value * 10^(-scale)`，全程不经 IEEE-754 浮点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactDecimal {
    pub value: i128,
    pub scale: u32,
}

impl ExactDecimal {
    pub fn parse(raw: &str) -> Result<Self, Reason> {
        if raw.is_empty() {
            return Err(Reason::Blank);
        }
        if raw.trim() != raw || !crate::spreadsheet::numeric(raw) {
            return Err(Reason::Ambiguous);
        }
        let negative = raw.starts_with('-');
        let digits = raw.strip_prefix(['-', '+']).unwrap_or(raw);
        let (mantissa, exp_str) = digits.split_once(['e', 'E']).unwrap_or((digits, "0"));
        let exp: i32 = exp_str.parse().map_err(|_| Reason::Overflow)?;
        let frac = mantissa.split_once('.').map_or(0usize, |(_, f)| f.len()) as i64;
        let mut val = 0i128;
        for b in mantissa.bytes().filter(|&b| b != b'.') {
            val = val
                .checked_mul(10)
                .and_then(|v| v.checked_add(i128::from(b - b'0')))
                .ok_or(Reason::Overflow)?;
        }
        if negative {
            val = val.checked_neg().ok_or(Reason::Overflow)?;
        }
        let net_scale = frac - i64::from(exp);
        if net_scale >= 0 {
            if net_scale > 30 {
                return Err(Reason::Overflow);
            }
            Ok(Self {
                value: val,
                scale: net_scale as u32,
            })
        } else {
            let mul_places = (-net_scale) as u32;
            if mul_places > 30 {
                return Err(Reason::Overflow);
            }
            let factor = 10i128.checked_pow(mul_places).ok_or(Reason::Overflow)?;
            Ok(Self {
                value: val.checked_mul(factor).ok_or(Reason::Overflow)?,
                scale: 0,
            })
        }
    }

    pub fn checked_add(self, other: Self) -> Result<Self, Reason> {
        let target = self.scale.max(other.scale);
        let a = self.rescale_exact(target)?;
        let b = other.rescale_exact(target)?;
        Ok(Self {
            value: a.checked_add(b).ok_or(Reason::Overflow)?,
            scale: target,
        })
    }

    fn rescale_exact(self, target_scale: u32) -> Result<i128, Reason> {
        if target_scale >= self.scale {
            let diff = target_scale - self.scale;
            let factor = 10i128.checked_pow(diff).ok_or(Reason::Overflow)?;
            self.value.checked_mul(factor).ok_or(Reason::Overflow)
        } else {
            let diff = self.scale - target_scale;
            let factor = 10i128.checked_pow(diff).ok_or(Reason::Overflow)?;
            if self.value % factor != 0 {
                return Err(Reason::SubCent);
            }
            Ok(self.value / factor)
        }
    }

    pub fn round_to(self, precision: u32, method: RoundingMethod) -> Result<i128, Reason> {
        if precision >= self.scale {
            return self.rescale_exact(precision);
        }
        let drop = self.scale - precision;
        let factor = 10i128.checked_pow(drop).ok_or(Reason::Overflow)?;
        let q = self.value / factor;
        let r = self.value % factor;
        if r == 0 {
            return Ok(q);
        }
        match method {
            RoundingMethod::Strict => Err(Reason::SubCent),
            RoundingMethod::HalfUp => {
                let abs_r = r.unsigned_abs();
                let half = (factor as u128) / 2;
                if abs_r >= half {
                    if self.value >= 0 {
                        q.checked_add(1).ok_or(Reason::Overflow)
                    } else {
                        q.checked_sub(1).ok_or(Reason::Overflow)
                    }
                } else {
                    Ok(q)
                }
            }
            RoundingMethod::HalfEven => {
                let abs_r = r.unsigned_abs();
                let half = (factor as u128) / 2;
                let round_away = if abs_r > half {
                    true
                } else if abs_r < half {
                    false
                } else {
                    q.unsigned_abs() % 2 == 1
                };
                if round_away {
                    if self.value >= 0 {
                        q.checked_add(1).ok_or(Reason::Overflow)
                    } else {
                        q.checked_sub(1).ok_or(Reason::Overflow)
                    }
                } else {
                    Ok(q)
                }
            }
            RoundingMethod::Floor => {
                if r < 0 {
                    q.checked_sub(1).ok_or(Reason::Overflow)
                } else {
                    Ok(q)
                }
            }
            RoundingMethod::Ceil => {
                if r > 0 {
                    q.checked_add(1).ok_or(Reason::Overflow)
                } else {
                    Ok(q)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToleranceStatus {
    ExactEqual,
    WithinTolerance,
    ExceededTolerance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RoundingComparison {
    pub expected_rounded: i128,
    pub published: i128,
    /// 始终保留原始有符号差额（`published - expected_rounded`），即使在容差内也不抹平。
    pub raw_difference: i128,
    pub within_tolerance: bool,
    pub status: ToleranceStatus,
}

/// 按规则对一组原始十进制明细执行逐行或汇总后舍入，返回目标精度整数值（例如 precision=2 时单位为分）。
pub fn aggregate_with_rounding(items: &[&str], policy: RoundingPolicy) -> Result<i128, Reason> {
    policy.validate()?;
    match policy.stage {
        RoundingStage::PerRow => {
            let mut sum = 0i128;
            for raw in items {
                let dec = ExactDecimal::parse(raw)?;
                let rounded = dec.round_to(policy.precision, policy.method)?;
                sum = sum.checked_add(rounded).ok_or(Reason::Overflow)?;
            }
            Ok(sum)
        }
        RoundingStage::AfterSum => {
            let mut sum = ExactDecimal { value: 0, scale: 0 };
            for raw in items {
                let dec = ExactDecimal::parse(raw)?;
                sum = sum.checked_add(dec)?;
            }
            sum.round_to(policy.precision, policy.method)
        }
    }
}

/// 比较重算结果与发布值，保留原始差额并区分精确相等、容差内与超出容差。
pub fn compare_with_tolerance(
    expected_rounded: i128,
    published: i128,
    policy: RoundingPolicy,
) -> Result<RoundingComparison, Reason> {
    policy.validate()?;
    let raw_difference = published
        .checked_sub(expected_rounded)
        .ok_or(Reason::Overflow)?;
    let abs_diff = raw_difference.unsigned_abs();
    let tol = policy.tolerance as u128;
    let (status, within_tolerance) = if abs_diff == 0 {
        (ToleranceStatus::ExactEqual, true)
    } else if abs_diff <= tol {
        (ToleranceStatus::WithinTolerance, true)
    } else {
        (ToleranceStatus::ExceededTolerance, false)
    };
    Ok(RoundingComparison {
        expected_rounded,
        published,
        raw_difference,
        within_tolerance,
        status,
    })
}
