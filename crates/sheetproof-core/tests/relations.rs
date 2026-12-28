mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    package::{Graph, Source, Target},
};

fn graph(target: &str) -> Result<Graph, Code> {
    let sheet = link("same", "worksheet", target);
    let missing = link("absent", "styles", "missing.xml");
    let external = r#"<Relationship Id="external" Type="urn:any" TargetMode="External" Target="https://invalid.invalid/MARKER"/>"#;
    let cycle = link("same", "any", "../custom/book.xml");
    let data = zip(&[
        ("[Content_Types].xml", &types(&main_type())),
        ("_rels/.rels", &root().replace("/custom/", "./custom/")),
        ("custom/book.xml", &book()),
        (
            "custom/_rels/book.xml.rels",
            &rels(&format!("{sheet}{missing}{external}")),
        ),
        ("tabs/t.xml", "<worksheet/>"),
        ("tabs/_rels/t.xml.rels", &rels(&cycle)),
        ("unused.xml", "<unused/>"),
        (
            "_rels/ghost.xml.rels",
            &rels(&link("same", "any", "unused.xml")),
        ),
    ]);
    open(&data, &ScanControl::default())?
        .graph()
        .map_err(|d| d.code)
}

#[test]
fn scoped_ids_reachability_and_cycles() {
    let g = graph("../tabs/./t.xml").unwrap();
    for (source, id) in [
        (Source::Root, 3),
        (Source::Part(3), 5),
        (Source::Part(5), 3),
        (Source::Missing(8), 7),
    ] {
        assert_eq!(g.edge(source, "same").unwrap().target, Target::Part(id));
    }
    assert_eq!(
        g.edge(Source::Part(3), "absent").unwrap().target,
        Target::Missing
    );
    assert_eq!(
        g.edge(Source::Part(3), "external").unwrap().target,
        Target::External
    );
    assert!(g.has_cycle());
    assert!((1..=6).all(|i| g.reachable(i)));
    assert!(!g.reachable(7) && !g.reachable(8));
    assert_eq!(g.incoming(3).count(), 2);
}

#[test]
fn reject_ambiguous_and_escaping_targets() {
    for target in [
        "../../tabs/t.xml",
        "//host/t.xml",
        "http://invalid.invalid",
        "%2e%2e/t.xml",
        "..%2ftabs/t.xml",
        "a\\b",
        "a#b",
        "foo//../t.xml",
        "a/..",
        "",
    ] {
        assert_eq!(
            graph(target).err(),
            Some(Code::InvalidRelationship),
            "{target}"
        );
    }
    assert!(graph("/tabs/t.xml").is_ok());
}

#[test]
fn trace_renamed_cache_and_external_excel_link() {
    let control = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-06-renamed-parts.xlsx"),
        &control,
    )
    .unwrap();
    let g = wb.graph().unwrap();
    let def = wb.lookup("xl/pivotCache/zz_definition_a.xml").unwrap();
    let rec = wb.lookup("xl/pivotCache/zz_records_a.xml").unwrap();
    assert_eq!(g.incoming(def).count(), 3);
    assert!(g.reachable(rec));
    assert!(!g.has_cycle());
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-03-pivot-deleted.xlsx"),
        &control,
    )
    .unwrap();
    let g = wb.graph().unwrap();
    let def = wb
        .lookup("xl/pivotCache/pivotCacheDefinition1.xml")
        .unwrap();
    assert_eq!(
        g.edge(Source::Part(def), "rId2").unwrap().target,
        Target::External
    );
}

#[test]
fn external_target_never_connects_and_duplicate_id_fails() {
    use std::net::TcpListener;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let edge = format!(
        r#"<Relationship Id="ext" Type="urn:custom" TargetMode="External" Target="http://{}/probe"/>"#,
        listener.local_addr().unwrap()
    );
    for copies in [1, 2] {
        let data = zip(&[
            ("[Content_Types].xml", &types(&main_type())),
            ("_rels/.rels", &root()),
            ("custom/book.xml", &book()),
            ("custom/_rels/book.xml.rels", &rels(&edge.repeat(copies))),
        ]);
        let control = ScanControl::default();
        let result = open(&data, &control).unwrap().graph();
        if copies == 1 {
            assert_eq!(
                result.unwrap().edge(Source::Part(3), "ext").unwrap().target,
                Target::External
            );
        } else {
            assert_eq!(result.err().unwrap().code, Code::InvalidRelationship);
        }
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
