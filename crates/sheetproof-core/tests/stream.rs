use sheetproof_core::{
    engine::{Budget, Code, Role, ScanControl},
    package::Package,
};
use std::{
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

fn archive(data: &[u8]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.start_file("part.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(data).unwrap();
    zip.finish().unwrap().into_inner()
}

fn open<'a>(
    bytes: &'a [u8],
    control: &'a ScanControl,
) -> Result<Package<'a, Cursor<&'a [u8]>>, Code> {
    Package::open(
        Cursor::new(bytes),
        Path::new("a.xlsx"),
        Role::Source,
        control,
    )
    .map_err(|d| d.code)
}

#[test]
fn declared_and_repeated_work_limits() {
    let data = archive(b"abcd");
    let control = ScanControl::new(Budget {
        part_bytes: 4,
        expanded_bytes: 4,
        work_bytes: 8,
        ..Budget::default()
    });
    let mut package = open(&data, &control).unwrap();
    assert_eq!(package.parts()[0].name(), "part.xml");
    for _ in 0..2 {
        let bytes = package
            .consume(1, |reader| {
                let mut out = Vec::new();
                reader.read_to_end(&mut out).map_err(|_| Code::ReadFailed)?;
                Ok(out)
            })
            .unwrap();
        assert_eq!(bytes, b"abcd");
    }
    assert_eq!(
        package.consume(1, |_| Ok(())).unwrap_err().code,
        Code::WorkLimit
    );
    for (part_bytes, expanded_bytes, expected) in
        [(3, 4, Code::PartLimit), (4, 3, Code::ExpandedLimit)]
    {
        let c = ScanControl::new(Budget {
            part_bytes,
            expanded_bytes,
            ..Budget::default()
        });
        assert_eq!(open(&data, &c).err().unwrap(), expected);
    }
}

#[test]
fn forged_size_crc_and_unconsumed_tail() {
    let control = ScanControl::default();
    let data = archive(b"abcde");
    let mut package = open(&data, &control).unwrap();
    assert_eq!(
        package.consume(1, |_| Ok(())).unwrap_err().code,
        Code::UnreadTail
    );
    for (local, central, value) in [(22, 24, 4u32), (14, 16, 0u32)] {
        let mut bad = data.clone();
        let i = bad.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
        bad[local..local + 4].copy_from_slice(&value.to_le_bytes());
        bad[i + central..i + central + 4].copy_from_slice(&value.to_le_bytes());
        let mut package = open(&bad, &control).unwrap();
        assert_eq!(package.drain(1).unwrap_err().code, Code::InvalidZip);
    }
}

#[test]
fn cancellation_between_chunks() {
    let data = archive(&vec![0; 128 * 1024]);
    let control = ScanControl::default();
    let mut package = open(&data, &control).unwrap();
    let error = package
        .consume(1, |reader| {
            let mut first = [0; 64];
            reader.read_exact(&mut first).unwrap();
            control.cancellation().cancel();
            let mut rest = Vec::new();
            reader
                .read_to_end(&mut rest)
                .map_err(|_| Code::ReadFailed)?;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.code, Code::Cancelled);
}

#[test]
fn real_export_and_small_part_limit() {
    let control = ScanControl::default();
    let mut package = open(
        include_bytes!("../../../fixtures/synthetic/m0-03-pivot-idfield.xlsx"),
        &control,
    )
    .unwrap();
    assert_eq!(package.parts().len(), 16);
    for i in 1..=16 {
        package.drain(i).unwrap();
    }
    let small = ScanControl::new(Budget {
        part_bytes: 1 << 20,
        ..Budget::default()
    });
    assert_eq!(
        open(
            include_bytes!("../../../fixtures/synthetic/m0-06-oversize-part.xlsx"),
            &small
        )
        .err()
        .unwrap(),
        Code::PartLimit
    );
}
