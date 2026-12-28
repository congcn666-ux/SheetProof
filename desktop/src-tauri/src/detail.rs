//! 只展示已确认的位置及匹配方式。缓存记录序号不映射为单元格。
use crate::{
    files::{Files, Keys},
    results::{translate_advice, Locale},
};
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{CheckReport, Code},
    privacy::{Hit, Site, TextSource, Unit},
    report::StatEvidence,
    spreadsheet::{column_letter, CellRange, SheetState},
};
use std::sync::Mutex;
use tauri::{State, WebviewWindow};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Matches,
    Differences,
    Gaps,
}

#[derive(Serialize, Default)]
pub struct Detail {
    locations: Vec<String>,
    consumers: usize,
    evidence: Vec<String>,
    truncated: bool,
}

fn cell(row: u32, column: u16) -> String {
    format!("{}{row}", column_letter(column).unwrap_or_default())
}
fn range(r: CellRange) -> String {
    let a = cell(r.first_row, r.first_col);
    let b = cell(r.last_row, r.last_col);
    if a == b {
        a
    } else {
        format!("{a}:{b}")
    }
}
fn sheet_for(r: &CheckReport, part: usize, locale: Locale) -> String {
    let Some(s) = r.labels.sheet(part) else {
        return match locale {
            Locale::Zh => format!("无法确认工作表 · 部件 {part}"),
            Locale::En => format!("Unknown worksheet · Part {part}"),
        };
    };
    match locale {
        Locale::Zh => {
            let state = match s.state {
                SheetState::Visible => "",
                SheetState::Hidden => "（隐藏）",
                SheetState::VeryHidden => "（深度隐藏）",
            };
            format!("第 {} 张表 · {}{state}", s.order, s.name)
        }
        Locale::En => {
            let state = match s.state {
                SheetState::Visible => "",
                SheetState::Hidden => " (Hidden)",
                SheetState::VeryHidden => " (Very Hidden)",
            };
            format!("Sheet {} · {}{state}", s.order, s.name)
        }
    }
}
fn source_for(s: TextSource, locale: Locale) -> &'static str {
    match (locale, s) {
        (Locale::Zh, TextSource::CommentAuthor(_)) => "批注作者",
        (Locale::Zh, TextSource::CommentBody(_)) => "批注正文",
        (Locale::Zh, TextSource::SheetName) => "工作表名",
        (Locale::Zh, TextSource::DefinedName) => "定义名称",
        (Locale::Zh, TextSource::DefinedText) => "名称引用文本",
        (Locale::Zh, TextSource::Creator) => "作者",
        (Locale::Zh, TextSource::Title) => "标题",
        (Locale::Zh, TextSource::ModifiedBy) => "上次修改者",
        (Locale::Zh, TextSource::Description) => "说明",
        (Locale::Zh, TextSource::CoreText) => "文档属性",
        (Locale::Zh, TextSource::RevisionProperty) => "修订属性",
        (Locale::Zh, TextSource::CustomName) => "自定义属性名",
        (Locale::Zh, TextSource::CustomText) => "自定义属性值",
        (Locale::Zh, TextSource::FormulaLiteral) => "公式文本常量",
        (Locale::Zh, TextSource::LinkDisplay) => "链接显示文字",
        (Locale::Zh, TextSource::LinkTarget) => "链接目标",
        (Locale::Zh, TextSource::LinkLocation) => "链接位置",
        (Locale::Zh, TextSource::LinkTooltip) => "链接提示",
        (Locale::Zh, TextSource::ChartTitle) => "图表标题",
        (Locale::Zh, TextSource::ChartSeriesName) => "图表系列名称",
        (Locale::Zh, TextSource::ChartCategory) => "图表分类缓存",
        (Locale::Zh, TextSource::ChartValue) => "图表数值缓存",
        (Locale::Zh, TextSource::ThreadedCommentBody) => "线程批注正文",
        (Locale::Zh, TextSource::ThreadedPerson) => "线程批注人员信息",
        (Locale::Zh, TextSource::ExternalSheetName) => "外链工作表名",
        (Locale::Zh, TextSource::ExternalDefinedName) => "外链定义名称",
        (Locale::Zh, TextSource::ExternalCacheCell) => "外链离线缓存单元格",
        (Locale::Zh, TextSource::ExternalLinkTarget) => "外链目标字符串",
        (Locale::Zh, TextSource::DrawingText) => "绘图形状正文",
        (Locale::Zh, TextSource::DrawingTitle) => "绘图对象标题",
        (Locale::Zh, TextSource::DrawingAltText) => "绘图替代文字",
        (Locale::En, TextSource::CommentAuthor(_)) => "Comment author",
        (Locale::En, TextSource::CommentBody(_)) => "Comment body",
        (Locale::En, TextSource::SheetName) => "Worksheet name",
        (Locale::En, TextSource::DefinedName) => "Defined name",
        (Locale::En, TextSource::DefinedText) => "Defined name text",
        (Locale::En, TextSource::Creator) => "Author",
        (Locale::En, TextSource::Title) => "Title",
        (Locale::En, TextSource::ModifiedBy) => "Last modified by",
        (Locale::En, TextSource::Description) => "Description",
        (Locale::En, TextSource::CoreText) => "Core property",
        (Locale::En, TextSource::RevisionProperty) => "Revision property",
        (Locale::En, TextSource::CustomName) => "Custom property name",
        (Locale::En, TextSource::CustomText) => "Custom property value",
        (Locale::En, TextSource::FormulaLiteral) => "Formula string literal",
        (Locale::En, TextSource::LinkDisplay) => "Hyperlink display text",
        (Locale::En, TextSource::LinkTarget) => "Hyperlink target",
        (Locale::En, TextSource::LinkLocation) => "Hyperlink location",
        (Locale::En, TextSource::LinkTooltip) => "Hyperlink tooltip",
        (Locale::En, TextSource::ChartTitle) => "Chart title",
        (Locale::En, TextSource::ChartSeriesName) => "Chart series name",
        (Locale::En, TextSource::ChartCategory) => "Chart category cache",
        (Locale::En, TextSource::ChartValue) => "Chart value cache",
        (Locale::En, TextSource::ThreadedCommentBody) => "Threaded comment body",
        (Locale::En, TextSource::ThreadedPerson) => "Threaded comment person",
        (Locale::En, TextSource::ExternalSheetName) => "External workbook sheet name",
        (Locale::En, TextSource::ExternalDefinedName) => "External defined name",
        (Locale::En, TextSource::ExternalCacheCell) => "External link cached cell",
        (Locale::En, TextSource::ExternalLinkTarget) => "External link target",
        (Locale::En, TextSource::DrawingText) => "Drawing shape text",
        (Locale::En, TextSource::DrawingTitle) => "Drawing object title",
        (Locale::En, TextSource::DrawingAltText) => "Drawing alt text",
    }
}
fn reason_for(hit: Hit, locale: Locale) -> String {
    match locale {
        Locale::Zh => {
            let mut flags = vec![if hit.exact {
                "原文相同"
            } else {
                "规范化后相同"
            }];
            for (show, label) in [
                (hit.short, "短值"),
                (hit.cached, "保存值"),
                (hit.precision_risk, "精度风险"),
                (hit.collision, "多个原值归一"),
                (hit.changes.nfc, "字符组合"),
                (hit.changes.width, "数字宽度"),
                (hit.changes.phone, "号码格式"),
                (hit.changes.domain, "域名大小写"),
                (hit.changes.final_x, "末位 X"),
            ] {
                if show {
                    flags.push(label)
                }
            }
            flags.join("、")
        }
        Locale::En => {
            let mut flags = vec![if hit.exact {
                "Exact match"
            } else {
                "Normalized match"
            }];
            for (show, label) in [
                (hit.short, "short value"),
                (hit.cached, "cached value"),
                (hit.precision_risk, "precision risk"),
                (hit.collision, "multiple source values normalized"),
                (hit.changes.nfc, "Unicode NFC"),
                (hit.changes.width, "digit width"),
                (hit.changes.phone, "phone formatting"),
                (hit.changes.domain, "domain case"),
                (hit.changes.final_x, "trailing X"),
            ] {
                if show {
                    flags.push(label)
                }
            }
            flags.join(", ")
        }
    }
}
fn position_for(r: &CheckReport, site: Site, locale: Locale) -> String {
    match (locale, site) {
        (Locale::Zh, Site::Cell(c)) => {
            let p = c.position;
            let mut name = format!(
                "{} → {}",
                sheet_for(r, c.part, locale),
                cell(p.row, p.column)
            );
            if p.row_hidden {
                name.push_str(" · 隐藏行");
            }
            if p.column_hidden {
                name.push_str(" · 隐藏列");
            }
            if c.formula_cache {
                name.push_str(" · 公式保存值");
            }
            if let Some(i) = c.shared_index {
                name.push_str(&format!(" → 共享字符串索引 {i}"));
            }
            name
        }
        (Locale::En, Site::Cell(c)) => {
            let p = c.position;
            let mut name = format!(
                "{} → {}",
                sheet_for(r, c.part, locale),
                cell(p.row, p.column)
            );
            if p.row_hidden {
                name.push_str(" · Hidden row");
            }
            if p.column_hidden {
                name.push_str(" · Hidden column");
            }
            if c.formula_cache {
                name.push_str(" · Formula cache");
            }
            if let Some(i) = c.shared_index {
                name.push_str(&format!(" → Shared string #{i}"));
            }
            name
        }
        (Locale::Zh, Site::String { index, .. }) => format!("共享字符串索引 {index}"),
        (Locale::En, Site::String { index, .. }) => format!("Shared string #{index}"),
        (
            Locale::Zh,
            Site::Dictionary {
                field,
                slot,
                references,
                ..
            },
        ) => format!("字段索引 {field} → 字典索引 {slot}，已读引用 {references} 次"),
        (
            Locale::En,
            Site::Dictionary {
                field,
                slot,
                references,
                ..
            },
        ) => format!("Field #{field} → Dictionary #{slot} ({references} references read)"),
        (Locale::Zh, Site::Record(s)) => {
            let link = s
                .slot
                .map_or_else(|| "直接值".into(), |n| format!("字典索引 {n}"));
            format!("缓存第 {} 条记录 → 字段索引 {} → {link}", s.row, s.field)
        }
        (Locale::En, Site::Record(s)) => {
            let link = s
                .slot
                .map_or_else(|| "inline value".into(), |n| format!("Dictionary #{n}"));
            format!("Cache record #{} → Field #{} → {link}", s.row, s.field)
        }
        (Locale::Zh, Site::Text(t)) => {
            let name = t
                .sheet
                .map_or_else(|| format!("部件 {}", t.part), |n| sheet_for(r, n, locale));
            let at = t
                .area
                .map(|a| format!(" · {}", range(a)))
                .unwrap_or_default();
            format!(
                "{name}{at} → {} · 序号 {}",
                source_for(t.source, locale),
                t.ordinal
            )
        }
        (Locale::En, Site::Text(t)) => {
            let name = t
                .sheet
                .map_or_else(|| format!("Part {}", t.part), |n| sheet_for(r, n, locale));
            let at = t
                .area
                .map(|a| format!(" · {}", range(a)))
                .unwrap_or_default();
            format!(
                "{name}{at} → {} · #{}",
                source_for(t.source, locale),
                t.ordinal
            )
        }
    }
}

fn unit_label_for(u: Unit, locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => u.label(),
        Locale::En => match u {
            Unit::Cell => "Cells",
            Unit::UnusedString => "Unused shared strings",
            Unit::UnknownString => "Strings with unknown reference state",
            Unit::DictionaryItem => "Dictionary items",
            Unit::Record => "Cache records",
            Unit::Text => "Text locations",
        },
    }
}

#[cfg(test)]
fn detail(r: &CheckReport, kind: Kind, index: usize, offset: usize) -> Result<Detail, Code> {
    detail_localized(r, kind, index, offset, Locale::Zh)
}

fn detail_localized(
    r: &CheckReport,
    kind: Kind,
    index: usize,
    offset: usize,
    locale: Locale,
) -> Result<Detail, Code> {
    let mut out = Detail::default();
    let missing = Code::BindingChanged;
    match kind {
        Kind::Matches => {
            let local = r.privacy.local();
            let f = local.findings(index, 1).items.pop().ok_or(missing)?;
            let cache = f
                .evidence
                .iter()
                .any(|e| matches!(e.unit, Unit::DictionaryItem | Unit::Record));
            if cache {
                let users = local.consumers(f.location, offset, 10);
                out.consumers = users.total;
                if users.total == 0 {
                    out.locations.push(match locale {
                        Locale::Zh => "文件内部缓存，无法确定所属工作表".into(),
                        Locale::En => {
                            "Internal file cache — owning worksheet cannot be confirmed".into()
                        }
                    });
                }
                if offset > 0 && offset >= users.total {
                    return Err(missing);
                }
                for u in users.items {
                    let area = u
                        .location
                        .map(|a| match locale {
                            Locale::Zh => format!(" · 展示区 {}", range(a)),
                            Locale::En => format!(" · Display range {}", range(a)),
                        })
                        .unwrap_or_default();
                    let default_field = match locale {
                        Locale::Zh => "禁发字段",
                        Locale::En => "Restricted field",
                    };
                    out.locations.push(format!(
                        "{} → {}{area} → {}",
                        sheet_for(r, u.sheet, locale),
                        u.name,
                        r.labels.field(f.field).unwrap_or(default_field)
                    ));
                }
                out.evidence.push(match locale {
                    Locale::Zh => "缓存字段和字典索引从 0 开始，展示区仅用于定位透视表。".into(),
                    Locale::En => {
                        "Cache field and dictionary indices are 0-based; display range locates the pivot table only.".into()
                    }
                });
            }
            for e in f.evidence {
                out.truncated |= e.samples_truncated;
                let link = e
                    .definition
                    .map(|n| match locale {
                        Locale::Zh => format!(" · 缓存定义 {n}"),
                        Locale::En => format!(" · Cache definition #{n}"),
                    })
                    .unwrap_or_default();
                out.evidence.push(match locale {
                    Locale::Zh => format!("{} · 部件 {}{link}", e.unit.label(), e.part),
                    Locale::En => {
                        format!("{} · Part {}{link}", unit_label_for(e.unit, locale), e.part)
                    }
                });
                for s in e.samples {
                    let at = position_for(r, s.site, locale);
                    if !cache {
                        out.locations.push(at.clone());
                    }
                    out.evidence
                        .push(format!("{at} · {}", reason_for(s.hit, locale)));
                }
            }
        }
        Kind::Differences => {
            let s = r
                .statistics
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .ok_or(missing)?;
            let issue = s.issues(index, 1).items.pop().ok_or(missing)?;
            out.evidence.push(match locale {
                Locale::Zh => format!("规则 {} · {}", issue.rule, r.labels.statistics),
                Locale::En => format!("Rule {} · {}", issue.rule, r.labels.statistics),
            });
            if let StatEvidence::Rows(_, p) = issue.evidence {
                out.locations.extend(p.rows.iter().map(|n| match locale {
                    Locale::Zh => format!("第 {n} 行"),
                    Locale::En => format!("Row {n}"),
                }));
                out.truncated = p.count as usize > p.rows.len();
            } else {
                out.locations
                    .extend(issue.published_rows.iter().map(|row| match locale {
                        Locale::Zh => format!("发布表第 {} 行", row.number),
                        Locale::En => format!("Published row {}", row.number),
                    }));
                out.truncated = issue.published_row_count > issue.published_rows.len();
            }
            if out.locations.is_empty() {
                out.locations.push(match locale {
                    Locale::Zh => "没有可确认的单行位置，请核对分组范围。".into(),
                    Locale::En => {
                        "No single row location can be confirmed; inspect the grouped range.".into()
                    }
                });
            }
        }
        Kind::Gaps => {
            let g = r
                .privacy
                .coverage_issues(index, 1)
                .items
                .pop()
                .ok_or(missing)?;
            out.evidence.push(match locale {
                Locale::Zh => format!("规则 {} · {}", g.rule, g.advice),
                Locale::En => format!("Rule {} · {}", g.rule, translate_advice(g.advice, locale)),
            });
            if let Some(p) = g.part {
                let name = p.sheet.map_or_else(
                    || match locale {
                        Locale::Zh => format!("发布文件部件 {}", p.part),
                        Locale::En => format!("Published file part {}", p.part),
                    },
                    |s| sheet_for(r, s, locale),
                );
                let at = p
                    .anchor
                    .map(|(row, col)| match locale {
                        Locale::Zh => format!(" · 对象起点 {}", cell(row, col)),
                        Locale::En => format!(" · Anchor {}", cell(row, col)),
                    })
                    .unwrap_or_default();
                out.locations.push(format!("{name}{at}"));
            } else if let Some(field) = g.field {
                out.locations.push(match locale {
                    Locale::Zh => format!("原表禁发字段 {field}"),
                    Locale::En => format!("Source restricted field #{field}"),
                });
            }
        }
    }
    Ok(out)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn issue_detail(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
    kind: Kind,
    index: usize,
    offset: usize,
    locale: Option<Locale>,
) -> Result<Detail, Code> {
    let locale = locale.unwrap_or_default();
    crate::results::read(&state, window.label(), keys, id, move |r| {
        detail_localized(r, kind, index, offset, locale)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheetproof_core::{engine::Session, policy::Policy};
    use std::path::Path;

    #[test]
    fn consumers_are_confirmed_links_only() {
        let mut doc: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        doc["statistics"] = "off".into();
        doc["automation"]["require_statistics"] = false.into();
        let policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let root = Path::new("../../fixtures/synthetic");
        let mut r = Session::new(&policy)
            .run(
                &root.join("m0-02-source.xlsx"),
                &root.join("m0-05-shared-cache.xlsx"),
                |_| {},
            )
            .unwrap();
        let d = detail(&r, Kind::Matches, 0, 0).unwrap();
        assert_eq!(d.consumers, 2);
        assert_eq!(d.locations.len(), 2);
        assert_ne!(d.locations[0], d.locations[1]);
        assert!(d.evidence.iter().any(|s| s.contains("缓存第 1 条记录")));
        assert!(!serde_json::to_string(&d).unwrap().contains("S001"));
        assert!(detail(&r, Kind::Matches, 1, 0).is_err());
        assert!(detail(&r, Kind::Matches, 0, 10).is_err());
        r.privacy.caches[0].users.clear();
        let d = detail(&r, Kind::Matches, 0, 0).unwrap();
        assert_eq!(d.locations, ["文件内部缓存，无法确定所属工作表"]);
    }
}
