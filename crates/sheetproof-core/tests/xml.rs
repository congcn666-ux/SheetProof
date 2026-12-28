use sheetproof_core::{
    engine::{Budget, Code, Role, ScanControl},
    package::xml::{walk, Node},
};

fn parse(data: &str, budget: Budget) -> Result<String, Code> {
    let mut out = String::new();
    walk(
        &mut data.as_bytes(),
        Role::Source,
        &ScanControl::new(budget),
        |event| {
            if let Node::Text(text) = event {
                out.push_str(text);
            }
            Ok(())
        },
    )?;
    Ok(out)
}

#[test]
fn limits_include_boundary() {
    let budget = Budget {
        xml_depth: 2,
        text_bytes: 4,
        event_bytes: 16,
        ..Budget::default()
    };
    assert_eq!(parse("<a><b>ab&amp;c</b></a>", budget).unwrap(), "ab&c");
    assert_eq!(parse("<a><b><c/></b></a>", budget), Err(Code::XmlDepth));
    assert_eq!(
        parse("<a>ab<![CDATA[cde]]></a>", budget),
        Err(Code::TextLimit)
    );
    assert_eq!(parse("<a>ab&amp;cd</a>", budget), Err(Code::TextLimit));
    assert_eq!(parse("<a><!--123456789--></a>", budget).unwrap(), "");
    assert_eq!(
        parse("<a><!--1234567890--></a>", budget),
        Err(Code::EventLimit)
    );
    assert_eq!(
        parse("<a><!--1234567890123456789", budget),
        Err(Code::EventLimit)
    );
}

#[test]
fn reject_dtd_external_and_bad_xml() {
    for data in [
        "<!DOCTYPE a SYSTEM 'file:///MARKER'><a/>",
        "<!DOCTYPE a [<!ENTITY ext SYSTEM 'https://invalid.invalid'>]><a>&ext;</a>",
    ] {
        assert_eq!(parse(data, Budget::default()), Err(Code::DtdForbidden));
    }
    for data in [
        "",
        "<a>",
        "<a></b>",
        "<a/><b/>",
        "<a>&ext;</a>",
        "<a x='&bogus;'/>",
        "<a:z/>",
        "<a x='1' x='2'/>",
        "<a/>extra",
        "<a>&#0;</a>",
    ] {
        assert_eq!(
            parse(data, Budget::default()),
            Err(Code::InvalidXml),
            "{data}"
        );
    }
}

#[test]
fn namespaces_and_entity_text() {
    let mut bytes=br#"<p:a xmlns:p="urn:m" xmlns:q="urn:r" q:id="x&amp;y"><p:b>&#65;<![CDATA[<>]]></p:b></p:a>"#.as_slice();
    let mut seen = 0;
    walk(
        &mut bytes,
        Role::Published,
        &ScanControl::default(),
        |node| {
            if let Node::Start(tag) = node {
                assert_eq!(tag.ns, "urn:m");
                if tag.name == "a" {
                    assert_eq!(tag.attr_ns("urn:r", "id"), Some("x&y"));
                }
                seen += 1;
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(seen, 2);
    assert_eq!(
        parse("<a>&#65;<![CDATA[<>]]></a>", Budget::default()).unwrap(),
        "A<>"
    );
}

#[test]
fn real_zip_xml_and_cross_element_limit() {
    use sheetproof_core::package::{xml::append_text, Package};
    use std::{io::Cursor, path::Path};
    let control = ScanControl::default();
    let data = include_bytes!("../../../fixtures/synthetic/m0-03-pivot-idfield.xlsx");
    let mut package = Package::open(
        Cursor::new(data),
        Path::new("fixture.xlsx"),
        Role::Source,
        &control,
    )
    .unwrap();
    for ordinal in 1..=16 {
        package
            .consume(ordinal, |r| walk(r, Role::Source, &control, |_| Ok(())))
            .unwrap();
    }
    let mut out = String::new();
    assert_eq!(append_text(&mut out, "学", 4), Ok(()));
    assert_eq!(append_text(&mut out, "1", 4), Ok(()));
    assert_eq!(append_text(&mut out, "2", 4), Err(Code::TextLimit));
    assert_eq!(out, "学1");
}

#[test]
fn xml_cancel_is_not_success() {
    let control = ScanControl::default();
    let mut bytes = b"<a><b/></a>".as_slice();
    assert_eq!(
        walk(&mut bytes, Role::Published, &control, |_| {
            control.cancellation().cancel();
            Ok(())
        }),
        Err(Code::Cancelled)
    );
}

#[test]
fn total_events_count_empty_tag_as_start_and_end() {
    let limit = Budget {
        xml_events: 2,
        ..Budget::default()
    };
    assert_eq!(parse("<a/>", limit), Ok(String::new()));
    assert_eq!(parse("<a>x</a>", limit), Err(Code::EventLimit));
}
