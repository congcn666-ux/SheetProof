//! 物理位置与不同值分开计数。原始文本不会进入聚合结果。
use super::{
    charge, CacheIssue, CellSite, Hit, ObjectInventory, PartState, RecordCoverage, RecordSite,
    ReferenceState, SourceFields, Strength, TextIssue, TextScan, TextSite,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Issue, Kind, Workbook},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrivacyRule {
    Cell,
    Strings,
    Pivot,
    Text,
    Review,
}
impl PrivacyRule {
    pub fn id(self) -> &'static str {
        match self {
            Self::Cell => "PRIV-CELL",
            Self::Strings => "PRIV-SST",
            Self::Pivot => "PRIV-PIVOT",
            Self::Text => "PRIV-TEXT",
            Self::Review => "REVIEW-VALUE",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Cell,
    UnusedString,
    UnknownString,
    DictionaryItem,
    Record,
    Text,
}
#[derive(Clone, Copy)]
pub enum Site {
    Cell(CellSite),
    String {
        part: usize,
        index: usize,
        state: ReferenceState,
    },
    Dictionary {
        part: usize,
        field: usize,
        slot: usize,
        references: u64,
    },
    Record(RecordSite),
    Text(TextSite),
}
impl Site {
    fn key(self) -> (PrivacyRule, usize, Unit) {
        match self {
            Self::Cell(s) => (PrivacyRule::Cell, s.part, Unit::Cell),
            Self::String {
                part,
                state: ReferenceState::Unused,
                ..
            } => (PrivacyRule::Strings, part, Unit::UnusedString),
            Self::String { part, .. } => (PrivacyRule::Review, part, Unit::UnknownString),
            Self::Dictionary { part, .. } => (PrivacyRule::Pivot, part, Unit::DictionaryItem),
            Self::Record(s) => (PrivacyRule::Pivot, s.part, Unit::Record),
            Self::Text(s) => (PrivacyRule::Text, s.part, Unit::Text),
        }
    }
}
pub struct Example {
    pub site: Site,
    pub hit: Hit,
}
pub struct Group {
    pub field: u16,
    pub part: usize,
    pub rule: PrivacyRule,
    pub unit: Unit,
    pub positions: u64,
    pub distinct: usize,
    pub samples: Vec<Example>,
    pub(crate) values: BTreeSet<u32>,
}
impl Group {
    pub fn truncated(&self) -> bool {
        self.positions > self.samples.len() as u64
    }
}
struct Current {
    group: Group,
    last: u64,
}
struct Collector {
    left: usize,
    serial: u64,
    groups: BTreeMap<(PrivacyRule, u16, usize, Unit), Current>,
}
impl Collector {
    fn add(&mut self, site: Site, hits: &[Hit]) -> Result<(), Code> {
        self.serial += 1;
        let (rule, part, unit) = site.key();
        // 同一行中几个不同字段都可命中，但每个来源字段的记录数只增加一次。
        let pos = match site {
            Site::Record(s) => s.row,
            _ => self.serial,
        };
        for hit in hits {
            let rule = if hit.strength == Strength::Review {
                PrivacyRule::Review
            } else {
                rule
            };
            let field = hit.field;
            let key = (rule, field, part, unit);
            if !self.groups.contains_key(&key) {
                charge(&mut self.left, 512)?;
            }
            let cur = self.groups.entry(key).or_insert_with(|| Current {
                last: 0,
                group: Group {
                    field,
                    part,
                    rule,
                    unit,
                    positions: 0,
                    distinct: 0,
                    samples: Vec::new(),
                    values: BTreeSet::new(),
                },
            });
            if cur.group.values.insert(hit.value_id) {
                charge(&mut self.left, 64)?;
                cur.group.distinct += 1;
            }
            if cur.last != pos {
                cur.last = pos;
                cur.group.positions += 1;
                if cur.group.samples.len() < 20 {
                    charge(&mut self.left, 2 * std::mem::size_of::<Example>())?;
                    cur.group.samples.push(Example { site, hit: *hit });
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PrivacyGap {
    SourceField(u16),
    Package(usize),
    Read(usize, Code),
    Text(usize, TextIssue),
    Cache(usize, CacheIssue),
}
impl PrivacyGap {
    pub(crate) fn part(self) -> Option<usize> {
        Some(match self {
            Self::SourceField(_) => return None,
            Self::Package(p) | Self::Read(p, _) | Self::Text(p, _) | Self::Cache(p, _) => p,
        })
    }
}
pub struct CacheSummary {
    pub definition: usize,
    pub records: Option<usize>,
    pub users: Vec<super::PivotUser>,
    pub coverage: RecordCoverage,
    pub matched_rows: u64,
    pub record_values: usize,
    pub dictionary_only: Option<usize>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorStatus {
    #[default]
    NotPresent,
    Checked,
    Partial,
    Unsupported,
}

/// X1 四个扩展检测器的独立覆盖状态（仅实际通过完整扫描的部件升级为 `Checked`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DetectorCoverage {
    pub chart_cache: DetectorStatus,
    pub threaded_comments: DetectorStatus,
    pub external_links: DetectorStatus,
    pub drawing_text: DetectorStatus,
}

pub struct PrivacyReport {
    pub groups: Vec<Group>,
    pub caches: Vec<CacheSummary>,
    pub charts: Vec<super::ChartSummary>,
    pub detectors: DetectorCoverage,
    pub objects: ObjectInventory,
    pub gaps: Vec<PrivacyGap>,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct PrivacySummary {
    pub exact_groups: usize,
    pub review_groups: usize,
    /// 需复核的物理部件数和有缺口的原表字段数，不按原因重复计数。
    pub uncovered: usize,
}
impl PrivacyReport {
    pub fn summary(&self) -> PrivacySummary {
        // 字典和记录各有自己的数量单位，首页只报同一缓存、同一字段、同一规则一次。
        let definitions: BTreeMap<_, _> = self
            .caches
            .iter()
            .filter_map(|c| c.records.map(|p| (p, c.definition)))
            .collect();
        let logical: BTreeSet<_> = self
            .groups
            .iter()
            .map(|g| {
                let location = definitions.get(&g.part).copied().unwrap_or(g.part);
                (g.rule, g.field, location)
            })
            .collect();
        let review_groups = logical
            .iter()
            .filter(|(rule, _, _)| *rule == PrivacyRule::Review)
            .count();
        let uncovered = self
            .objects
            .parts
            .iter()
            .filter(|p| {
                matches!(
                    p.state,
                    PartState::Review(_)
                        | PartState::Partial
                        | PartState::Pending
                        | PartState::Failed(_)
                )
            })
            .count()
            + self
                .gaps
                .iter()
                .filter(|g| matches!(g, PrivacyGap::SourceField(_)))
                .count();
        PrivacySummary {
            review_groups,
            exact_groups: logical.len() - review_groups,
            uncovered,
        }
    }
    fn absorb(
        &mut self,
        result: Result<TextScan, Diagnostic>,
        cat: &Catalog,
        kinds: &[Kind],
    ) -> Result<(), Diagnostic> {
        match result {
            Ok(scan) => self.gaps.extend(
                scan.gaps
                    .into_iter()
                    .map(|(part, why)| PrivacyGap::Text(part, why)),
            ),
            Err(e) if recoverable(e.code) => {
                for item in cat.items().iter().filter(|p| kinds.contains(&p.kind)) {
                    self.gaps.push(PrivacyGap::Read(item.ordinal, e.code));
                }
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }
}
pub(crate) fn recoverable_code(code: Code) -> bool {
    recoverable(code)
}
fn recoverable(code: Code) -> bool {
    !matches!(
        code,
        Code::Cancelled
            | Code::Timeout
            | Code::IndexBudget
            | Code::ExpandedLimit
            | Code::WorkLimit
            | Code::ReadFailed
            | Code::InputChanged
    )
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn check_privacy(
        &mut self,
        cat: &Catalog,
        fields: &SourceFields,
    ) -> Result<PrivacyReport, Diagnostic> {
        self.check_privacy_with(cat, fields, &mut |_, _, _, _| {})
    }

    pub(crate) fn check_privacy_with(
        &mut self,
        cat: &Catalog,
        fields: &SourceFields,
        observe: &mut super::SheetObserver<'_>,
    ) -> Result<PrivacyReport, Diagnostic> {
        let role = self.role();
        let err = |code| Diagnostic { role, code };
        if role != Role::Published {
            return Err(err(Code::InvalidSelection));
        }
        let control = self.control();
        let index = fields.matcher(control).map_err(|code| Diagnostic {
            role: Role::Source,
            code,
        })?;
        let mut collector = Collector {
            left: index.bytes_left,
            serial: 0,
            groups: BTreeMap::new(),
        };
        let mut report = PrivacyReport {
            groups: Vec::new(),
            objects: self.object_inventory(cat)?,
            caches: Vec::new(),
            charts: Vec::new(),
            detectors: DetectorCoverage::default(),
            gaps: fields
                .reviews()
                .iter()
                .filter(|r| r.has_gaps())
                .map(|r| PrivacyGap::SourceField(r.id))
                .collect(),
        };
        for item in cat.items() {
            if item.issues.iter().any(|i| {
                matches!(
                    i,
                    Issue::ConflictingType | Issue::Orphan | Issue::Undeclared
                )
            }) {
                report.gaps.push(PrivacyGap::Package(item.ordinal));
            }
        }
        let book = self.workbook_id();
        let cells = self.scan_sheets_with(
            cat,
            &index,
            |site, hits| collector.add(Site::Cell(site), hits),
            observe,
        )?;
        if cells.missing_sheets > 0 {
            report.gaps.push(PrivacyGap::Package(book));
        }
        for sheet in cells.sheets {
            if let Some(f) = sheet.failure {
                report.gaps.push(PrivacyGap::Read(sheet.part, f.code));
            }
            if let Some((_, code)) = sheet.first_issue {
                report.gaps.push(PrivacyGap::Read(sheet.part, code));
            }
        }
        for (part, code) in cells.string_gaps {
            report
                .gaps
                .push(PrivacyGap::Read(part.unwrap_or(book), code));
        }
        for item in cells.strings {
            if !matches!(item.state, ReferenceState::Referenced(_)) {
                collector
                    .add(
                        Site::String {
                            part: item.part,
                            index: item.index,
                            state: item.state,
                        },
                        &item.hits,
                    )
                    .map_err(err)?;
            }
        }
        let mut text = |site, hits: &[Hit]| collector.add(Site::Text(site), hits);
        report.absorb(
            self.scan_comments(cat, &index, &mut text),
            cat,
            &[Kind::Comments],
        )?;
        report.absorb(
            self.scan_metadata(cat, &index, &mut text),
            cat,
            &[Kind::Workbook, Kind::CoreProperties, Kind::CustomProperties],
        )?;
        report.absorb(
            self.scan_expressions(cat, &index, &mut text),
            cat,
            &[Kind::Worksheet, Kind::Relationships],
        )?;
        let chart_scan = self.scan_charts(cat, &report.objects, &index, &mut text)?;
        let chart_had_parts = !chart_scan.summaries.is_empty() || !chart_scan.gaps.is_empty();
        let chart_has_gap =
            !chart_scan.gaps.is_empty() || chart_scan.summaries.iter().any(|s| !s.complete);
        report.detectors.chart_cache = if !chart_had_parts {
            DetectorStatus::NotPresent
        } else if chart_has_gap {
            DetectorStatus::Partial
        } else {
            DetectorStatus::Checked
        };
        for (part, code, issue) in chart_scan.gaps {
            if let Some(c) = code {
                report.gaps.push(PrivacyGap::Read(part, c));
            }
            if let Some(i) = issue {
                report.gaps.push(PrivacyGap::Text(part, i));
            }
        }
        for summary in &chart_scan.summaries {
            if summary.complete {
                let slot = &mut report.objects.parts[summary.part - 1];
                if slot.state == PartState::Review(super::ObjectKind::Chart) {
                    slot.state = PartState::Checked;
                }
            }
        }
        report.charts = chart_scan.summaries;
        let threaded_present = report.objects.parts.iter().any(|p| {
            matches!(
                p.state,
                PartState::Review(super::ObjectKind::ThreadedComment | super::ObjectKind::Person)
            )
        });
        let threaded = self.scan_threaded_comments(cat, &report.objects, &index, &mut text)?;
        let threaded_has_gap = !threaded.gaps.is_empty();
        for (part, code, issue) in threaded.gaps {
            if let Some(c) = code {
                report.gaps.push(PrivacyGap::Read(part, c));
            }
            if let Some(i) = issue {
                report.gaps.push(PrivacyGap::Text(part, i));
            }
        }
        for &part in &threaded.checked_comment_parts {
            report
                .gaps
                .retain(|g| !matches!(g, PrivacyGap::Text(p, TextIssue::Threaded) if *p == part));
            let slot = &mut report.objects.parts[part - 1];
            if slot.state == PartState::Review(super::ObjectKind::ThreadedComment) {
                slot.state = PartState::Checked;
            }
        }
        for &part in &threaded.checked_person_parts {
            let slot = &mut report.objects.parts[part - 1];
            if slot.state == PartState::Review(super::ObjectKind::Person) {
                slot.state = PartState::Checked;
            }
        }
        report.detectors.threaded_comments = if !threaded_present {
            DetectorStatus::NotPresent
        } else if threaded_has_gap {
            DetectorStatus::Partial
        } else {
            DetectorStatus::Checked
        };
        let ext_present = report
            .objects
            .parts
            .iter()
            .any(|p| p.state == PartState::Review(super::ObjectKind::ExternalLink));
        let ext_links = self.scan_external_links(cat, &report.objects, &index, &mut text)?;
        let ext_unsupported = ext_links
            .gaps
            .iter()
            .any(|(_, c, i)| c.is_none() && *i == Some(TextIssue::Unsupported));
        let ext_has_gap = !ext_links.gaps.is_empty();
        for (part, code, issue) in ext_links.gaps {
            if let Some(c) = code {
                report.gaps.push(PrivacyGap::Read(part, c));
            }
            if let Some(i) = issue {
                report.gaps.push(PrivacyGap::Text(part, i));
            }
        }
        for &part in &ext_links.checked_parts {
            let slot = &mut report.objects.parts[part - 1];
            if slot.state == PartState::Review(super::ObjectKind::ExternalLink) {
                slot.state = PartState::Checked;
            }
        }
        report.detectors.external_links = if !ext_present {
            DetectorStatus::NotPresent
        } else if ext_unsupported {
            DetectorStatus::Unsupported
        } else if ext_has_gap {
            DetectorStatus::Partial
        } else {
            DetectorStatus::Checked
        };
        let draw_present = report
            .objects
            .parts
            .iter()
            .any(|p| p.state == PartState::Review(super::ObjectKind::Drawing));
        let drawings = self.scan_drawings(cat, &report.objects, &index, &mut text)?;
        let draw_unsupported = drawings
            .gaps
            .iter()
            .any(|(_, c, i)| c.is_none() && *i == Some(TextIssue::Unsupported));
        let draw_has_gap = !drawings.gaps.is_empty();
        for (part, code, issue) in drawings.gaps {
            if let Some(c) = code {
                report.gaps.push(PrivacyGap::Read(part, c));
            }
            if let Some(i) = issue {
                report.gaps.push(PrivacyGap::Text(part, i));
            }
        }
        for &part in &drawings.checked_parts {
            let slot = &mut report.objects.parts[part - 1];
            if slot.state == PartState::Review(super::ObjectKind::Drawing) {
                slot.state = PartState::Checked;
            }
        }
        report.detectors.drawing_text = if !draw_present {
            DetectorStatus::NotPresent
        } else if draw_unsupported {
            DetectorStatus::Unsupported
        } else if draw_has_gap {
            DetectorStatus::Partial
        } else {
            DetectorStatus::Checked
        };
        match self.pivot_map(cat) {
            Ok(map) => {
                report
                    .gaps
                    .extend(map.gaps.into_iter().map(PrivacyGap::Package));
                for link in map.caches {
                    let part = link.definition;
                    let cache = match self
                        .scan_cache(&link, &index, |s, h| collector.add(Site::Record(s), h))
                    {
                        Ok(v) => v,
                        Err(e) if recoverable(e.code) => {
                            report.gaps.push(PrivacyGap::Read(part, e.code));
                            if let Some(r) = link.records {
                                report.gaps.push(PrivacyGap::Read(r, e.code));
                            }
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    if let RecordCoverage::Unreadable(code) = cache.coverage {
                        report
                            .gaps
                            .push(PrivacyGap::Read(link.records.unwrap_or(part), code));
                    }
                    for &issue in &cache.dictionary.issues {
                        let location = match issue {
                            CacheIssue::InvalidIndex
                            | CacheIssue::RecordWidth
                            | CacheIssue::RecordCount => link.records.unwrap_or(part),
                            _ => part,
                        };
                        report.gaps.push(PrivacyGap::Cache(location, issue));
                    }
                    for (field, values) in cache.dictionary.fields.iter().enumerate() {
                        for (slot, item) in values.items.iter().enumerate() {
                            if !item.hits.is_empty() {
                                collector
                                    .add(
                                        Site::Dictionary {
                                            part,
                                            field,
                                            slot,
                                            references: item.references,
                                        },
                                        &item.hits,
                                    )
                                    .map_err(err)?;
                            }
                        }
                    }
                    report.caches.push(CacheSummary {
                        definition: part,
                        records: link.records,
                        users: link.users,
                        coverage: cache.coverage,
                        matched_rows: cache.matched_rows,
                        record_values: cache.distinct_record_values,
                        dictionary_only: cache.dictionary_only,
                    });
                }
                for part in map.unbound_records {
                    if let Err(e) = self.scan_unbound_records(part, &index, |s, h| {
                        collector.add(Site::Record(s), h)
                    }) {
                        if !recoverable(e.code) {
                            return Err(e);
                        }
                        report.gaps.push(PrivacyGap::Read(part, e.code));
                    }
                }
            }
            Err(e) if recoverable(e.code) => {
                report.gaps.push(PrivacyGap::Read(book, e.code));
                for p in cat.items().iter().filter(|p| {
                    matches!(
                        p.kind,
                        Kind::PivotTable | Kind::CacheDefinition | Kind::CacheRecords
                    )
                }) {
                    report.gaps.push(PrivacyGap::Read(p.ordinal, e.code));
                }
            }
            Err(e) => return Err(e),
        }
        control.check(role)?;
        for gap in &report.gaps {
            if let Some(id) = gap.part() {
                let p = &mut report.objects.parts[id - 1];
                if matches!(p.state, PartState::Pending | PartState::Structural) {
                    p.state = PartState::Partial;
                }
            }
        }
        for part in &mut report.objects.parts {
            if part.state == PartState::Pending {
                part.state = PartState::Checked;
            }
        }
        report.groups = collector.groups.into_values().map(|v| v.group).collect();
        Ok(report)
    }
}
