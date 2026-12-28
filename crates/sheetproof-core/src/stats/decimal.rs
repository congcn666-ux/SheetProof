//! 直接按十进制词法值移动小数点，不经过浮点数，不四舍五入。
use super::{
    rows::{Datum, Kind},
    Currency, Reading, Reason,
};

pub fn cents(raw: &str, unit: Currency) -> Result<i128, Reason> {
    scaled(raw, if unit == Currency::Yuan { 2 } else { 0 })
}
pub(super) fn scaled(raw: &str, scale: i64) -> Result<i128, Reason> {
    if raw.is_empty() {
        return Err(Reason::Blank);
    }
    if raw.trim() != raw || !crate::spreadsheet::numeric(raw) {
        return Err(Reason::Ambiguous);
    }
    let negative = raw.starts_with('-');
    let digits = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    let (mantissa, exponent) = digits.split_once(['e', 'E']).unwrap_or((digits, "0"));
    let fraction = mantissa.split_once('.').map_or(0, |(_, f)| f.len()) as i64;
    let mut significant = mantissa
        .bytes()
        .filter(|&b| b != b'.')
        .skip_while(|&b| b == b'0')
        .peekable();
    if significant.peek().is_none() {
        return Ok(0);
    }
    let power = exponent.parse::<i32>().map_err(|_| Reason::Overflow)? as i64 + scale - fraction;
    let mut value = 0i128;
    let mut zeros = 0i64;
    for digit in significant {
        if digit == b'0' {
            zeros += 1;
            continue;
        }
        value = shift(value, zeros + 1)?;
        let n = i128::from(digit - b'0');
        value = if negative {
            value.checked_sub(n)
        } else {
            value.checked_add(n)
        }
        .ok_or(Reason::Overflow)?;
        zeros = 0;
    }
    shift(value, zeros + power)
}
fn shift(value: i128, places: i64) -> Result<i128, Reason> {
    if places < 0 {
        return Err(Reason::SubCent);
    }
    if places > 38 {
        return Err(Reason::Overflow);
    }
    value
        .checked_mul(10i128.pow(places as u32))
        .ok_or(Reason::Overflow)
}
impl Datum {
    pub(super) fn decimal(&self, unit: Currency) -> Reading {
        let result = match self.kind {
            Kind::Merged => return Reading::Invalid(Reason::Merged),
            Kind::Blank => Err(Reason::Blank),
            Kind::Error => Err(Reason::CellError),
            Kind::Invalid => Err(Reason::Unsupported),
            Kind::Text if self.raw.contains(['e', 'E']) => Err(Reason::Ambiguous),
            Kind::Number | Kind::Text => cents(&self.raw, unit),
        };
        match result {
            Ok(v) if self.origin != super::Origin::Cell => Reading::Observed(v),
            Ok(v) => Reading::Value(v),
            Err(_) if self.formula && self.raw.is_empty() && self.kind != Kind::Error => {
                Reading::Invalid(Reason::MissingCache)
            }
            Err(reason) => Reading::Invalid(reason),
        }
    }
}
impl Reading {
    pub(super) fn plus(self, other: Self) -> Self {
        use Reading::*;
        match (self, other) {
            (Invalid(r), _) | (_, Invalid(r)) => Invalid(r),
            (NotRequested, v) | (v, NotRequested) => v,
            (Value(a), Value(b)) => a
                .checked_add(b)
                .map(Value)
                .unwrap_or(Invalid(Reason::Overflow)),
            (Observed(a), Observed(b) | Value(b)) | (Value(a), Observed(b)) => a
                .checked_add(b)
                .map(Observed)
                .unwrap_or(Invalid(Reason::Overflow)),
        }
    }
}
