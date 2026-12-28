//! 期望值只由原表生成。去重集合在归并后释放，不保留人员标识。
use super::{
    rows::{reserve, Datum, Kind},
    CountMode, Plan, Problem, RowAudit,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    privacy::{FieldSpec, SourceFields},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    MissingKey,
    UnreliableKey,
    UnknownGroup,
    Overflow,
    Blank,
    CellError,
    Ambiguous,
    SubCent,
    Unsupported,
    MissingCache,
    Merged,
    FractionalCount,
    NegativeCount,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reading {
    #[default]
    NotRequested,
    Value(i128),
    Observed(i128),
    Invalid(Reason),
}
#[derive(Default)]
pub struct Detail {
    pub rows: u32,
    pub count: Reading,
    pub duplicates: Problem,
    pub bad_keys: Problem,
    pub amount: Reading,
    pub bad_amounts: Problem,
}
pub struct Expected {
    pub audit: RowAudit,
    pub groups: BTreeMap<String, Detail>,
    pub group_sum: Reading,
    pub global: Reading,
    pub amount: Reading,
}
#[derive(Default)]
struct Accumulator {
    detail: Detail,
    keys: BTreeSet<(bool, String)>,
}
fn key(value: &Datum) -> Result<(bool, &str), Reason> {
    if value.origin != super::Origin::Cell {
        return Err(Reason::UnreliableKey);
    }
    match value.kind {
        Kind::Text => Ok((false, &value.raw)),
        Kind::Number if value.raw.len() <= 15 && value.raw.bytes().all(|b| b.is_ascii_digit()) => {
            Ok((true, &value.raw))
        }
        Kind::Merged => Err(Reason::Merged),
        Kind::Blank => Err(Reason::MissingKey),
        _ => Err(Reason::UnreliableKey),
    }
}
impl Plan<'_> {
    pub fn expected<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
    ) -> Result<Option<Expected>, Diagnostic> {
        if matches!(self, Self::NotRequested) {
            return Ok(None);
        }
        self.accumulate(wb, cat, None).map(|(e, _)| Some(e))
    }

    /// 同一遍明细流中先处理所有禁发列，再应用统计专用的隐藏行与组键规则。
    pub fn expected_with_fields<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        specs: &[FieldSpec],
    ) -> Result<(Expected, SourceFields), Diagnostic> {
        let (expected, fields) = self.accumulate(wb, cat, Some(specs))?;
        Ok((
            expected,
            fields.ok_or(Diagnostic {
                role: Role::Source,
                code: Code::InvalidField,
            })?,
        ))
    }

    fn accumulate<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        specs: Option<&[FieldSpec]>,
    ) -> Result<(Expected, Option<SourceFields>), Diagnostic> {
        let Self::Requested(m) = self else {
            return Err(Diagnostic {
                role: wb.role(),
                code: Code::InvalidSelection,
            });
        };
        let role = wb.role();
        if role != Role::Source {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut groups = BTreeMap::<String, Accumulator>::new();
        let mut all = BTreeSet::new();
        let mode = m.rules.count.map(|v| v.mode);
        let mut invalid = None;
        let (audit, fields) = m.walk_and_index(wb, cat, specs, None, |group, row, left| {
            let name = group.ok_or(Code::InvalidSelection)?;
            let entry = match groups.get_mut(name) {
                Some(g) => g,
                None => {
                    reserve(left, 768 + name.len())?;
                    groups.entry(name.to_owned()).or_default()
                }
            };
            let detail = &mut entry.detail;
            detail.rows += 1;
            if let Some(money) = m.rules.money {
                let value = row.money.decimal(money.source_unit);
                let next = detail.amount.plus(value);
                if matches!(value, Reading::Invalid(_))
                    || (next == Reading::Invalid(Reason::Overflow) && detail.amount != next)
                {
                    detail.bad_amounts.add(row.number);
                }
                detail.amount = next;
            }
            match mode {
                None => {}
                Some(CountMode::Rows) => detail.count = Reading::Value(detail.rows.into()),
                Some(CountMode::Distinct(_)) => match key(&row.count) {
                    Ok((numeric, id)) => {
                        if !entry.keys.insert((numeric, id.to_owned())) {
                            detail.duplicates.add(row.number);
                        } else {
                            reserve(left, 128 + id.len())?;
                            if all.insert((numeric, id.to_owned())) {
                                reserve(left, 128 + id.len())?;
                            }
                        }
                        if detail.bad_keys.count == 0 {
                            detail.count = Reading::Value(entry.keys.len() as i128);
                        }
                    }
                    Err(why) => {
                        detail.bad_keys.add(row.number);
                        detail.count = Reading::Invalid(why);
                        invalid.get_or_insert(why);
                    }
                },
            }
            Ok(())
        })?;
        if audit.details == 0 || !audit.problems.is_empty() {
            invalid = Some(Reason::UnknownGroup)
        }
        let mut group_sum = 0i128;
        let mut amount =
            if m.rules.money.is_some() && (audit.details == 0 || !audit.problems.is_empty()) {
                Reading::Invalid(Reason::UnknownGroup)
            } else {
                Reading::NotRequested
            };
        let groups = groups
            .into_iter()
            .map(|(name, g)| {
                if let Reading::Value(n) = g.detail.count {
                    group_sum += n;
                }
                amount = amount.plus(g.detail.amount);
                (name, g.detail)
            })
            .collect();
        let total = |requested: bool, n| {
            if !requested {
                Reading::NotRequested
            } else if let Some(reason) = invalid {
                Reading::Invalid(reason)
            } else {
                Reading::Value(n)
            }
        };
        Ok((
            Expected {
                audit,
                amount,
                groups,
                group_sum: total(mode.is_some(), group_sum),
                global: total(
                    matches!(mode, Some(CountMode::Distinct(_))),
                    all.len() as i128,
                ),
            },
            fields,
        ))
    }
}
