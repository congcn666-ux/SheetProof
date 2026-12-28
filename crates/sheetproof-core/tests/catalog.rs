mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    package::{Issue, Kind},
};

#[test]
fn reconcile_physical_parts_and_dispatch_orphans() {
    let ct = types(&format!(
        r#"{}<Override PartName="/unexpected/data.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
        main_type()
    ));
    let orphan =
        format!(r#"<pivotCacheDefinition xmlns="{MAIN}"><cacheFields/></pivotCacheDefinition>"#);
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><extLst><ext uri="urn:custom"/></extLst></worksheet>"#
    );
    let sst = format!(r#"<sst xmlns="{MAIN}"/>"#);
    let data = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &book()),
        ("unexpected/data.xml", &orphan),
        ("not-a-sheet.bin", &sheet),
        ("text.xml", &sst),
        ("unknown.dat", "<custom/>"),
        ("wrong.xml", "<bad>"),
        ("spoof.xml", r#"<worksheet xmlns="urn:wrong"/>"#),
    ]);
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    assert_eq!(catalog.items().len(), wb.parts().len());
    for (i, item) in catalog.items().iter().enumerate() {
        assert_eq!(item.ordinal, i + 1);
        assert_eq!(item.reachable, i < 3);
    }
    assert_eq!(
        catalog
            .candidates(Kind::CacheDefinition)
            .collect::<Vec<_>>(),
        [4]
    );
    assert!(catalog
        .item(4)
        .unwrap()
        .issues
        .contains(&Issue::ConflictingType));
    assert_eq!(catalog.candidates(Kind::Worksheet).collect::<Vec<_>>(), [5]);
    let sheet = catalog.item(5).unwrap();
    for reason in [Issue::Orphan, Issue::Undeclared, Issue::Extension] {
        assert!(sheet.issues.contains(&reason));
    }
    assert_eq!(
        catalog.candidates(Kind::SharedStrings).collect::<Vec<_>>(),
        [6]
    );
    assert!(catalog
        .item(7)
        .unwrap()
        .issues
        .contains(&Issue::Unsupported));
    assert!(catalog
        .item(8)
        .unwrap()
        .issues
        .contains(&Issue::Unreadable(Code::InvalidXml)));
    assert_eq!(catalog.item(9).unwrap().kind, Kind::Unknown);
}

#[test]
fn renamed_parts_keep_kind_and_shared_cache_is_counted_once() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-06-renamed-parts.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    assert_eq!(catalog.items().len(), 15);
    assert!(catalog.items().iter().all(|part| part.reachable));
    for kind in [Kind::CacheDefinition, Kind::CacheRecords] {
        assert_eq!(catalog.candidates(kind).count(), 1);
    }
    assert_eq!(catalog.candidates(Kind::PivotTable).count(), 2);
    assert_eq!(catalog.candidates(Kind::Worksheet).count(), 2);
}

#[test]
fn orphan_malformed_cache_preserves_declaration() {
    let ct = types(&format!(
        r#"{}<Override PartName="/x.bin" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml"/>"#,
        main_type()
    ));
    let data = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &book()),
        ("x.bin", "<"),
    ]);
    let c = ScanControl::default();
    let catalog = open(&data, &c).unwrap().catalog().unwrap();
    let item = catalog.item(4).unwrap();
    assert_eq!(item.declared_kind, Some(Kind::CacheRecords));
    assert_eq!(item.kind, Kind::Unknown);
    assert!(item.issues.contains(&Issue::Unreadable(Code::InvalidXml)));
}

use sheetproof_core::privacy::{ObjectKind, PartState};
#[test]
fn picture_with_drawing_anchor_and_orphan_use_distinct_review_locations() {
    let ct = types(&format!(
        r#"{}<Default Extension="png" ContentType="image/png"/>"#,
        main_type()
    ));
    let wb = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="A" sheetId="1" r:id="s"/></sheets></workbook>"#
    );
    let drawing = format!(
        r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:r="{OFFICE}">
        <d:twoCellAnchor><d:from><d:col>2</d:col><d:row>4</d:row></d:from><d:pic><d:blip r:embed="obj"/></d:pic></d:twoCellAnchor></d:wsDr>"#
    );
    let bytes = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &wb),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("s", "worksheet", "../a.xml")),
        ),
        (
            "a.xml",
            &format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#),
        ),
        ("_rels/a.xml.rels", &rels(&link("draw", "drawing", "d.xml"))),
        ("d.xml", &drawing),
        ("_rels/d.xml.rels", &rels(&link("obj", "image", "p.png"))),
        ("p.png", "fake"),
        ("orphan.png", "fake"),
    ]);
    let c = ScanControl::default();
    let mut book = open(&bytes, &c).unwrap();
    let cat = book.catalog().unwrap();
    let inventory = book.object_inventory(&cat).unwrap();
    assert_eq!(inventory.parts.len(), cat.items().len());
    assert_eq!(inventory.count(ObjectKind::Image), 2);
    assert_eq!(inventory.count(ObjectKind::Drawing), 1);
    let picture = &inventory.parts[book.lookup("p.png").unwrap() - 1];
    assert_eq!(picture.state, PartState::Review(ObjectKind::Image));
    assert_eq!(picture.sheet, book.lookup("a.xml"));
    assert_eq!(picture.anchor, Some((5, 3)));
    assert_eq!(inventory.parts.last().unwrap().sheet, None);
    assert_eq!(
        inventory.status(ObjectKind::Chart),
        PartState::NotApplicable
    );
}
#[test]
fn connections_model_embeddings_and_extensions_are_never_cleared_by_absence_of_hits() {
    let tab = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/><extLst/></worksheet>"#);
    let edges = ["connections", "externalLink", "oleObject", "chart", "model"]
        .iter()
        .map(|n| link(n, n, &format!("../{n}.xml")))
        .collect::<String>();
    let bytes = sheets(
        "",
        &edges,
        &[
            ("connections.xml", "<c/>"),
            ("externalLink.xml", "<l/>"),
            ("oleObject.xml", "<e/>"),
            ("chart.xml", "<chart/>"),
            ("model.xml", "<m/>"),
            ("orphan.xml", &tab),
            ("unknown.xml", "<x/>"),
        ],
    );
    let c = ScanControl::default();
    let mut wb = open(&bytes, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let inventory = wb.object_inventory(&cat).unwrap();
    use ObjectKind::*;
    for kind in [
        Connection,
        ExternalLink,
        Embedding,
        Chart,
        Model,
        Extension,
        Unknown,
    ] {
        assert_eq!(inventory.count(kind), 1, "{kind:?}");
    }
    assert_eq!(inventory.status(Image), PartState::NotApplicable);
}
