//! 独立保存公示区行。只读取屏幕所对应的单元格，透视关系仅用于识别来源。
use super::{rows::reserve, Currency, Plan, Reading, Reason, RowAudit};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
};
use std::{
    collections::BTreeMap,
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    #[default]
    NotRequested,
    Cell,
    Formula,
    Pivot,
    UncertainPivot,
}
#[derive(Default)]
pub struct PublishedRow {
    pub number: u32,
    pub count: Reading,
    pub amount: Reading,
    pub group_origin: Origin,
    pub count_origin: Origin,
    pub amount_origin: Origin,
}
pub struct Published {
    pub audit: RowAudit,
    pub groups: BTreeMap<String, Vec<PublishedRow>>,
    pub total: Option<PublishedRow>,
}

use crate::privacy::{PrivacyReport, SourceFields};
pub(super) struct Joined<'a> {
    pub fields: &'a SourceFields,
    pub result: Option<Result<PrivacyReport, Diagnostic>>,
}
impl Plan<'_> {
    /// 全包隐私扫描向选中的公示区分发同一份单元格事件。未请求或统计准备失败仍扫描隐私。
    pub fn scan_published<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        fields: &SourceFields,
    ) -> Result<(PrivacyReport, Result<Option<Published>, Diagnostic>), Diagnostic> {
        let mut join = Joined {
            fields,
            result: None,
        };
        let published = self.read_published(wb, cat, Some(&mut join));
        let privacy = match join.result {
            Some(result) => result?,
            None => wb.check_privacy(cat, fields)?,
        };
        Ok((privacy, published))
    }
    pub fn published<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
    ) -> Result<Option<Published>, Diagnostic> {
        self.read_published(wb, cat, None)
    }
    fn read_published<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        joined: Option<&mut Joined<'_>>,
    ) -> Result<Option<Published>, Diagnostic> {
        let Self::Requested(m) = self else {
            return Ok(None);
        };
        let role = wb.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut groups = BTreeMap::<String, Vec<PublishedRow>>::new();
        let mut total = None;
        let (audit, _) = m.walk_and_index(wb, cat, None, joined, |group, row, left| {
            let mut item = PublishedRow {
                number: row.number,
                group_origin: row.group.origin,
                ..Default::default()
            };
            if m.rules.count.is_some() {
                let value = row.count.decimal(Currency::Fen);
                item.count_origin = row.count.origin;
                item.count = match value {
                    Reading::Invalid(Reason::SubCent) => Reading::Invalid(Reason::FractionalCount),
                    Reading::Value(n) | Reading::Observed(n) if n < 0 => {
                        Reading::Invalid(Reason::NegativeCount)
                    }
                    other => other,
                };
            }
            if let Some(money) = m.rules.money {
                item.amount = row.money.decimal(money.published_unit);
                item.amount_origin = row.money.origin;
            }
            if let Some(name) = group {
                reserve(left, 2 * std::mem::size_of::<PublishedRow>())?;
                if let Some(rows) = groups.get_mut(name) {
                    rows.push(item)
                } else {
                    reserve(left, 128 + name.len())?;
                    groups.insert(name.to_owned(), vec![item]);
                }
            } else {
                total = Some(item)
            }
            Ok(())
        })?;
        Ok(Some(Published {
            audit,
            groups,
            total,
        }))
    }
}
