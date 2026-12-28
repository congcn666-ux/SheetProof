//! v1 规则可能含私有表名和列名。只显式导出，不提供 Debug 或透传解析器错误。
mod migrate;
mod template;
#[cfg(windows)]
pub use migrate::migrate_policy_file;
pub use migrate::{
    migrate_policy_bytes, MigratedPolicy, MigrationAction, MigrationChange, MigrationError,
    CURRENT_POLICY_VERSION,
};
pub use template::{
    ConflictKind, ShiftKind, TemplateAreaSummary, TemplateConflict, TemplateEvaluation,
    TemplateFieldSummary, TemplatePreview, TemplateRebind, TemplateShift,
};

use crate::{
    engine::Budget,
    privacy::{Placeholder, Semantic},
    spreadsheet::{column_letter, CellRange, SheetState},
    stats::{Count, GroupMode, Money, PlanError, Rules, Total},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};
use thiserror::Error;

const MAX_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{self:?}")]
#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyError {
    Unreadable,
    InputChanged,
    TooLarge,
    Malformed,
    Version,
    Selection,
    InvalidField,
    StatisticsRequired,
    InvalidStatistics,
    InvalidBudget,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    policy_version: u32,
    normalization_version: u32,
    source: Area,
    prohibited: Vec<Field>,
    statistics: Statistics,
    automation: Automation,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Area {
    sheet_order: u32,
    sheet_id: u32,
    sheet_name: String,
    state: SheetState,
    header_row: u32,
    headers: Vec<Header>,
    data: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    column: u16,
    title: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    column: u16,
    semantic: Semantic,
    matching: Matching,
    exclude: Vec<Placeholder>,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Matching {
    SemanticV1,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Statistics {
    Off,
    Verify(Verification),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Verification {
    published: Area,
    source_group: u16,
    published_group: u16,
    group_mode: GroupMode,
    exclude_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<Count>,
    #[serde(skip_serializing_if = "Option::is_none")]
    money: Option<Money>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<Total>,
}
impl Verification {
    fn rules(&self) -> Rules {
        Rules {
            source_group: self.source_group,
            published_group: self.published_group,
            count: self.count,
            money: self.money,
            total: self.total,
            group_mode: self.group_mode,
            exclude_hidden: self.exclude_hidden,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Automation {
    require_statistics: bool,
    privacy: Privacy,
    report: Report,
    budget: Limits,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Privacy {
    AllSupported,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Report {
    SafeSummary,
}

/// 规则只能收紧预算。未列出的项沿用 v1 上限。
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Limits {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entries: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    part_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expanded_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xml_depth: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    match_candidates: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xml_events: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout_seconds: Option<u64>,
}
impl Limits {
    fn compile(&self) -> Result<Budget, PolicyError> {
        if self.version != 1 {
            return Err(PolicyError::Version);
        }
        let mut b = Budget::default();
        macro_rules! lower {
            ($($key:ident),+) => {$(
                if let Some(n)=self.$key {
                    if n==0|| n>b.$key{return Err(PolicyError::InvalidBudget)}
                    b.$key=n;
                }
            )+}
        }
        lower!(
            input_bytes,
            entries,
            part_bytes,
            expanded_bytes,
            work_bytes,
            xml_depth,
            text_bytes,
            match_candidates,
            event_bytes,
            xml_events,
            index_bytes
        );
        if let Some(n) = self.timeout_seconds {
            if n == 0 || n > b.timeout.as_secs() {
                return Err(PolicyError::InvalidBudget);
            }
            b.timeout = Duration::from_secs(n);
        }
        Ok(b)
    }
}
impl Area {
    fn from_binding(binding: &Binding) -> Result<Self, PolicyError> {
        let (sheet_name, titles) = binding.header_identity();
        let s = binding.selection();
        let r = s.data;
        let first = column_letter(r.first_col).ok_or(PolicyError::Selection)?;
        let last = column_letter(r.last_col).ok_or(PolicyError::Selection)?;
        Ok(Self {
            sheet_order: s.sheet_order,
            sheet_id: binding.sheet_id(),
            sheet_name: sheet_name.to_owned(),
            state: binding.state(),
            header_row: s.header_row,
            headers: titles
                .iter()
                .map(|(&column, title)| Header {
                    column,
                    title: title.clone(),
                })
                .collect(),
            data: format!("{first}{}:{last}{}", r.first_row, r.last_row),
        })
    }

    fn range(&self) -> Result<CellRange, PolicyError> {
        let data = CellRange::parse(&self.data).ok_or(PolicyError::Selection)?;
        let mut seen = BTreeSet::new();
        if self.sheet_id == 0
            || self.sheet_order == 0
            || self.sheet_name.trim().is_empty()
            || self.header_row == 0
            || self.header_row >= data.first_row
            || self.headers.is_empty()
            || self.headers.iter().any(|h| {
                !(1..=16384).contains(&h.column)
                    || h.title.trim().is_empty()
                    || !seen.insert(h.column)
            })
        {
            return Err(PolicyError::Selection);
        }
        Ok(data)
    }
    fn title(&self, data: CellRange, col: u16) -> Result<&str, PlanError> {
        self.headers
            .iter()
            .find(|h| h.column == col && (data.first_col..=data.last_col).contains(&col))
            .map(|h| h.title.as_str())
            .ok_or(PlanError::Column)
    }
}

/// 仅可通过受限解析得到校验后的实例。
pub struct Policy {
    doc: Document,
    budget: Budget,
}
impl Policy {
    /// 桌面规则只从核心确认过的绑定生成，沿用 CLI 的版本、形状和预算校验。
    pub fn from_bindings(
        source: &Binding,
        fields: &[(u16, Semantic)],
        verification: Option<(&Binding, Rules)>,
    ) -> Result<Self, PolicyError> {
        if source.role() != Role::Source {
            return Err(PolicyError::Selection);
        }
        let selected: BTreeSet<_> = source.selected().iter().map(|c| c.column).collect();
        if fields.iter().any(|(c, _)| !selected.contains(c)) {
            return Err(PolicyError::InvalidField);
        }
        let statistics = match verification {
            None => Statistics::Off,
            Some((published, rules)) => {
                Plan::compile(source, published, rules)
                    .map_err(|_| PolicyError::InvalidStatistics)?;
                Statistics::Verify(Verification {
                    published: Area::from_binding(published)?,
                    source_group: rules.source_group,
                    published_group: rules.published_group,
                    group_mode: rules.group_mode,
                    exclude_hidden: rules.exclude_hidden,
                    count: rules.count,
                    money: rules.money,
                    total: rules.total,
                })
            }
        };
        let doc = Document {
            policy_version: 1,
            normalization_version: 1,
            source: Area::from_binding(source)?,
            prohibited: fields
                .iter()
                .map(|&(column, semantic)| Field {
                    column,
                    semantic,
                    matching: Matching::SemanticV1,
                    exclude: Vec::new(),
                })
                .collect(),
            statistics,
            automation: Automation {
                require_statistics: verification.is_some(),
                privacy: Privacy::AllSupported,
                report: Report::SafeSummary,
                budget: Limits {
                    version: 1,
                    ..Default::default()
                },
            },
        };
        Self::parse(&serde_json::to_vec(&doc).map_err(|_| PolicyError::Malformed)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, PolicyError> {
        if bytes.len() > MAX_BYTES {
            return Err(PolicyError::TooLarge);
        }
        let doc: Document = serde_json::from_slice(bytes).map_err(|_| PolicyError::Malformed)?;
        // 先直接反序列化以拒绝重复键，再核实 JSON 外形。Serde 默认还接受按位置排列的结构体数组等形式。
        let supplied: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| PolicyError::Malformed)?;
        if serde_json::to_value(&doc).map_err(|_| PolicyError::Malformed)? != supplied {
            return Err(PolicyError::Malformed);
        }
        if doc.policy_version != 1 || doc.normalization_version != 1 {
            return Err(PolicyError::Version);
        }
        let budget = doc.automation.budget.compile()?;
        let src = doc.source.range()?;
        let available: BTreeSet<_> = doc.source.headers.iter().map(|h| h.column).collect();
        let mut seen = BTreeSet::new();
        if doc.prohibited.is_empty()
            || doc.prohibited.iter().any(|f| {
                !seen.insert(f.column)
                    || !(src.first_col..=src.last_col).contains(&f.column)
                    || !available.contains(&f.column)
                    || f.exclude.iter().collect::<BTreeSet<_>>().len() != f.exclude.len()
            })
        {
            return Err(PolicyError::InvalidField);
        }
        match &doc.statistics {
            Statistics::Off if doc.automation.require_statistics => {
                return Err(PolicyError::StatisticsRequired)
            }
            Statistics::Off => {}
            Statistics::Verify(v) => {
                let dst = v.published.range()?;
                v.rules()
                    .validate(
                        |col| doc.source.title(src, col),
                        |col| v.published.title(dst, col),
                        v.published.header_row,
                        dst,
                    )
                    .map_err(|_| PolicyError::InvalidStatistics)?;
            }
        }
        Ok(Self { doc, budget })
    }
    pub fn budget(&self) -> Budget {
        self.budget
    }
    pub fn statistics_requested(&self) -> bool {
        matches!(self.doc.statistics, Statistics::Verify(_))
    }
    /// 导出的规则仅供本地可信环境使用，不能混入安全摘要。
    pub fn to_json(&self) -> Result<Vec<u8>, PolicyError> {
        serde_json::to_vec(&self.doc).map_err(|_| PolicyError::Malformed)
    }

    pub(crate) fn recheck_profile(&self) -> PolicyProfile {
        let source = SourceScope {
            sheet_order: self.doc.source.sheet_order,
            sheet_id: self.doc.source.sheet_id,
            sheet_name: self.doc.source.sheet_name.clone(),
            state: self.doc.source.state,
            header_row: self.doc.source.header_row,
            data: self.doc.source.data.clone(),
        };
        let by_col: std::collections::BTreeMap<_, _> = self
            .doc
            .source
            .headers
            .iter()
            .map(|h| (h.column, h.title.clone()))
            .collect();
        let fields = self
            .doc
            .prohibited
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let mut exclude = f.exclude.clone();
                exclude.sort_by_key(|p| format!("{p:?}"));
                (
                    f.column,
                    FieldProfile {
                        id: (idx + 1) as u16,
                        title: by_col.get(&f.column).cloned().unwrap_or_default(),
                        semantic: f.semantic,
                        exclude,
                    },
                )
            })
            .collect();
        let statistics = match &self.doc.statistics {
            Statistics::Off => None,
            Statistics::Verify(v) => Some(StatProfile {
                source_group: v.source_group,
                group_mode: v.group_mode,
                exclude_hidden: v.exclude_hidden,
                count_mode: v.count.map(|c| c.mode),
                money_source: v.money.map(|m| (m.source, m.source_unit, m.published_unit)),
                total_mode: v.total.map(|t| t.mode),
            }),
        };
        PolicyProfile {
            policy_version: self.doc.policy_version,
            normalization_version: self.doc.normalization_version,
            source,
            fields,
            statistics,
            budget: self.budget,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SourceScope {
    pub(crate) sheet_order: u32,
    pub(crate) sheet_id: u32,
    pub(crate) sheet_name: String,
    pub(crate) state: SheetState,
    pub(crate) header_row: u32,
    pub(crate) data: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FieldProfile {
    pub(crate) id: u16,
    pub(crate) title: String,
    pub(crate) semantic: Semantic,
    pub(crate) exclude: Vec<Placeholder>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct StatProfile {
    pub(crate) source_group: u16,
    pub(crate) group_mode: GroupMode,
    pub(crate) exclude_hidden: bool,
    pub(crate) count_mode: Option<CountMode>,
    pub(crate) money_source: Option<(u16, crate::stats::Currency, crate::stats::Currency)>,
    pub(crate) total_mode: Option<crate::stats::TotalMode>,
}

#[derive(Clone)]
pub(crate) struct PolicyProfile {
    pub(crate) policy_version: u32,
    pub(crate) normalization_version: u32,
    pub(crate) source: SourceScope,
    pub(crate) fields: std::collections::BTreeMap<u16, FieldProfile>,
    pub(crate) statistics: Option<StatProfile>,
    pub(crate) budget: Budget,
}

use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    privacy::FieldSpec,
    spreadsheet::{Binding, Selection},
    stats::{CountMode, Plan},
};
use std::io::{Read, Seek};

impl Policy {
    pub fn fields(&self) -> Vec<FieldSpec> {
        self.doc
            .prohibited
            .iter()
            .map(|f| {
                let mut spec = FieldSpec::new(f.column, f.semantic);
                for &item in &f.exclude {
                    spec.confirm_exclusion(item)
                }
                spec
            })
            .collect()
    }

    /// 即使未请求统计，发布表仍须全包检查，此时仅略过其统计范围绑定。
    pub fn bind<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
    ) -> Result<Option<Binding>, Diagnostic> {
        let role = wb.role();
        let err = |code| Diagnostic { role, code };
        let mut cols = BTreeSet::new();
        let area = match role {
            Role::Source => {
                cols.extend(self.doc.prohibited.iter().map(|f| f.column));
                if let Statistics::Verify(v) = &self.doc.statistics {
                    cols.insert(v.source_group);
                    if let Some(CountMode::Distinct(k)) = v.count.map(|c| c.mode) {
                        cols.insert(k);
                    }
                    if let Some(m) = v.money {
                        cols.insert(m.source);
                    }
                }
                &self.doc.source
            }
            Role::Published => {
                let Statistics::Verify(v) = &self.doc.statistics else {
                    return Ok(None);
                };
                cols.insert(v.published_group);
                if let Some(c) = v.count {
                    cols.insert(c.published);
                }
                if let Some(m) = v.money {
                    cols.insert(m.published);
                }
                &v.published
            }
        };
        let data = area.range().map_err(|_| err(Code::InvalidSelection))?;
        let selection = Selection {
            sheet_order: area.sheet_order,
            header_row: area.header_row,
            data,
            columns: cols.into_iter().collect(),
        };
        let b = wb.bind_statistics(cat, selection)?;
        if b.sheet_id() != area.sheet_id
            || b.state() != area.state
            || !b.matches_header(
                &area.sheet_name,
                area.headers.iter().map(|h| (h.column, &h.title)),
            )
        {
            return Err(err(Code::BindingChanged));
        }
        if role == Role::Source {
            let protected: BTreeSet<_> = self.doc.prohibited.iter().map(|f| f.column).collect();
            if b.merges.iter().any(|r| {
                r.first_row <= data.last_row
                    && r.last_row >= data.first_row
                    && protected.range(r.first_col..=r.last_col).next().is_some()
            }) {
                return Err(err(Code::InvalidMerge));
            }
            if b.selected()
                .iter()
                .any(|c| protected.contains(&c.column) && c.nonempty == 0)
            {
                return Err(err(Code::InvalidField));
            }
        }
        Ok(Some(b))
    }
    pub fn plan<'a>(
        &self,
        source: &'a Binding,
        published: Option<&'a Binding>,
    ) -> Result<Plan<'a>, PlanError> {
        match &self.doc.statistics {
            Statistics::Off => Ok(Plan::NotRequested),
            Statistics::Verify(v) => {
                Plan::compile(source, published.ok_or(PlanError::Role)?, v.rules())
            }
        }
    }
}

#[cfg(windows)]
impl Policy {
    pub(crate) fn field_titles(&self) -> Vec<String> {
        let by_column: std::collections::BTreeMap<_, _> = self
            .doc
            .source
            .headers
            .iter()
            .map(|h| (h.column, &h.title))
            .collect();
        self.doc
            .prohibited
            .iter()
            .map(|f| by_column[&f.column].clone())
            .collect()
    }
    pub fn open(path: &std::path::Path) -> Result<Self, PolicyError> {
        let bytes = crate::package::read_policy(path, MAX_BYTES).map_err(|code| match code {
            Code::InputTooLarge => PolicyError::TooLarge,
            _ => PolicyError::Unreadable,
        })?;
        Self::parse(&bytes)
    }

    /// 文件入口在输出前复核本次使用的规则。只在内存中比较解析后的配置，
    /// 忽略 JSON 排版和属性顺序变化，无法再确认时拒绝沿用旧结论。
    pub fn recheck(&self, path: &std::path::Path) -> Result<(), PolicyError> {
        let current = Self::open(path).map_err(|_| PolicyError::InputChanged)?;
        match (self.to_json(), current.to_json()) {
            (Ok(before), Ok(after)) if before == after => Ok(()),
            _ => Err(PolicyError::InputChanged),
        }
    }

    pub fn validate_files(
        &self,
        source: &std::path::Path,
        published: &std::path::Path,
    ) -> Result<(), Diagnostic> {
        use crate::package::{InputPair, Package};
        let control = crate::engine::ScanControl::new(self.budget);
        let mut inputs = InputPair::open(source, published, &control)?;
        let mut bind = |path: &std::path::Path, role| {
            let mut wb = Package::open(inputs.reader(role), path, role, &control)?.workbook()?;
            let cat = wb.catalog()?;
            self.bind(&mut wb, &cat)
        };
        let a = bind(source, Role::Source)?.ok_or(Diagnostic {
            role: Role::Source,
            code: Code::InvalidSelection,
        })?;
        let b = bind(published, Role::Published)?;
        self.plan(&a, b.as_ref()).map_err(|_| Diagnostic {
            role: Role::Published,
            code: Code::InvalidSelection,
        })?;
        inputs.finish((), &control)
    }
}
