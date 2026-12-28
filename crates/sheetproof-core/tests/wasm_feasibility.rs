//! 浏览器 WASM 路线分块随机读取、核心对照、超限受控与取消模拟测试（X2-05）。
//! 不使用任何 OS 文件句柄，通过固定块大小的 `ChunkedSliceReader` 模拟 Web Worker + `Blob.slice` 随机读取。
use sheetproof_core::{
    engine::{Assessment, Budget, Code, Decision, Role, ScanControl, Session},
    package::Package,
    policy::Policy,
    privacy::FieldSpec,
    privacy::Semantic,
    stats::{Count, CountMode, Currency, GroupMode, Money, Plan, Rules, Total, TotalMode},
};
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// 模拟浏览器 Web Worker 通过 `Blob.slice` 分块随机读取的内存适配器（零 OS 文件句柄）。
struct ChunkedSliceReader<'a> {
    data: &'a [u8],
    pos: usize,
    chunk_size: usize,
    read_calls: usize,
    seek_calls: usize,
    bytes_transferred: usize,
}

impl<'a> ChunkedSliceReader<'a> {
    fn new(data: &'a [u8], chunk_size: usize) -> Self {
        Self {
            data,
            pos: 0,
            chunk_size: chunk_size.max(64),
            read_calls: 0,
            seek_calls: 0,
            bytes_transferred: 0,
        }
    }
}

impl Read for ChunkedSliceReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let avail = self.data.len() - self.pos;
        let n = buf.len().min(self.chunk_size).min(avail);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        self.read_calls += 1;
        self.bytes_transferred += n;
        Ok(n)
    }
}

impl Seek for ChunkedSliceReader<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.seek_calls += 1;
        let next: i64 = match pos {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(d) => (self.data.len() as i64).saturating_add(d),
            SeekFrom::Current(d) => (self.pos as i64).saturating_add(d),
        };
        if next < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "negative seek"));
        }
        self.pos = (next as usize).min(self.data.len());
        Ok(self.pos as u64)
    }
}

#[test]
fn chunked_random_reader_matches_native_core_on_small_golden_sample() {
    let src_bytes = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
    let dst_bytes = include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx");
    let leak_bytes = include_bytes!("../../../fixtures/synthetic/m0-03-pivot-hidden.xlsx");
    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();

    // 1) 通过 4 KiB 分块随机读取器运行纯内存核验（零文件句柄、零上传）
    let ctl = ScanControl::default();
    let mut src_reader = ChunkedSliceReader::new(src_bytes, 4096);
    let mut dst_reader = ChunkedSliceReader::new(dst_bytes, 4096);

    let mut src_wb = Package::open(
        &mut src_reader,
        Path::new("mem-src.xlsx"),
        Role::Source,
        &ctl,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let mut dst_wb = Package::open(
        &mut dst_reader,
        Path::new("mem-dst.xlsx"),
        Role::Published,
        &ctl,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let src_cat = src_wb.catalog().unwrap();
    let dst_cat = dst_wb.catalog().unwrap();
    let src_b = policy.bind(&mut src_wb, &src_cat).unwrap().unwrap();
    let dst_b = policy.bind(&mut dst_wb, &dst_cat).unwrap().unwrap();
    let plan = Plan::compile(
        &src_b,
        &dst_b,
        Rules {
            source_group: 1,
            published_group: 1,
            group_mode: GroupMode::Exact,
            exclude_hidden: false,
            count: Some(Count {
                mode: CountMode::Distinct(2),
                published: 2,
            }),
            money: Some(Money {
                source: 3,
                published: 3,
                source_unit: Currency::Yuan,
                published_unit: Currency::Yuan,
            }),
            total: Some(Total {
                row: 4,
                mode: TotalMode::GlobalDistinct,
            }),
        },
    )
    .unwrap();
    let specs = [FieldSpec::new(2, Semantic::Identifier)];
    let (expected, fields) = plan
        .expected_with_fields(&mut src_wb, &src_cat, &specs)
        .unwrap();
    let (privacy, published) = plan.scan_published(&mut dst_wb, &dst_cat, &fields).unwrap();
    let stat_report = sheetproof_core::stats::StatReport {
        expected,
        published: published.unwrap().unwrap(),
        rules: Rules {
            source_group: 1,
            published_group: 1,
            group_mode: GroupMode::Exact,
            exclude_hidden: false,
            count: Some(Count {
                mode: CountMode::Distinct(2),
                published: 2,
            }),
            money: Some(Money {
                source: 3,
                published: 3,
                source_unit: Currency::Yuan,
                published_unit: Currency::Yuan,
            }),
            total: Some(Total {
                row: 4,
                mode: TotalMode::GlobalDistinct,
            }),
        },
    };
    let chunked_assess = Assessment::evaluate(&privacy, Ok(Some(&stat_report)));
    assert_eq!(chunked_assess.decision, Decision::Clear);
    assert_eq!(chunked_assess.runtime_exit(), 0);

    // 对照原生 Windows 文件路径 Session 结论完全一致
    let root = Path::new("../../fixtures/synthetic");
    let native = Session::new(&policy)
        .run(
            &root.join("m0-02-source.xlsx"),
            &root.join("m3-05-exact.xlsx"),
            |_| {},
        )
        .unwrap();
    assert_eq!(chunked_assess.decision, native.assessment().decision);
    assert_eq!(
        chunked_assess.runtime_exit(),
        native.assessment().runtime_exit()
    );

    // 确认确实经过分块随机读取
    drop(src_wb);
    drop(dst_wb);
    assert!(src_reader.read_calls > 1);
    assert!(src_reader.seek_calls > 0);
    assert!(dst_reader.read_calls > 1);

    // 泄露样本在分块内存读取下同样检出（隐藏表 + 透视缓存）
    let mut leak_reader = ChunkedSliceReader::new(leak_bytes, 4096);
    let mut leak_wb = Package::open(
        &mut leak_reader,
        Path::new("mem-leak.xlsx"),
        Role::Published,
        &ctl,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let leak_cat = leak_wb.catalog().unwrap();
    let leak_priv = leak_wb.check_privacy(&leak_cat, &fields).unwrap();
    assert!(!leak_priv.groups.is_empty());
    assert_eq!(Assessment::evaluate(&leak_priv, Ok(None)).runtime_exit(), 3);
}

#[test]
fn chunked_reader_enforces_tight_budget_and_cancellation_for_large_inputs() {
    let leak_bytes = include_bytes!("../../../fixtures/synthetic/m0-03-pivot-hidden.xlsx");

    // 1) 超限受控：收紧解压工作量上限，模拟大样本触发预算保护，绝不崩溃或返回通过
    let tight_budget = Budget {
        work_bytes: 512,
        ..Budget::default()
    };
    let tight_ctl = ScanControl::new(tight_budget);
    let mut r1 = ChunkedSliceReader::new(leak_bytes, 512);
    let err = Package::open(
        &mut r1,
        Path::new("large.xlsx"),
        Role::Published,
        &tight_ctl,
    )
    .and_then(|p| p.workbook())
    .and_then(|mut w| w.catalog().map(|_| ()))
    .err()
    .unwrap();
    assert_eq!(err.code, Code::WorkLimit);

    // 2) 取消受控：取消位触发后立即中止返回 Code::Cancelled
    let cancel_ctl = ScanControl::default();
    cancel_ctl.cancellation().cancel();
    let mut r2 = ChunkedSliceReader::new(leak_bytes, 1024);
    let cancel_err = Package::open(
        &mut r2,
        Path::new("cancel.xlsx"),
        Role::Published,
        &cancel_ctl,
    )
    .err()
    .unwrap();
    assert_eq!(cancel_err.code, Code::Cancelled);
}
