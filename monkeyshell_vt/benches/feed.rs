use criterion::{BatchSize, Criterion, Throughput, black_box, criterion_group, criterion_main};
use monkeyshell_vt::{Rgb, Vt};

const FG: Rgb = Rgb {
    r: 0xd3,
    g: 0xd7,
    b: 0xcf,
};
const BG: Rgb = Rgb {
    r: 0x00,
    g: 0x00,
    b: 0x00,
};
const TARGET_BYTES: usize = 2 * 1024 * 1024;

fn plain_text_corpus() -> Vec<u8> {
    let line = "the quick brown fox jumps over the lazy dog, line of ordinary terminal output\n";
    let mut data = Vec::with_capacity(TARGET_BYTES + line.len());
    while data.len() < TARGET_BYTES {
        data.extend_from_slice(line.as_bytes());
    }
    data
}

fn git_diff_like_corpus() -> Vec<u8> {
    let mut data = Vec::with_capacity(TARGET_BYTES + 256);
    let mut counter: u64 = 0;
    while data.len() < TARGET_BYTES {
        data.extend_from_slice(b"\x1b[1m\x1b[36mdiff --git a/src/lib.rs b/src/lib.rs\x1b[0m\n");
        data.extend_from_slice(b"\x1b[1mindex 1234567..89abcde 100644\x1b[0m\n");
        data.extend_from_slice(b"\x1b[1m--- a/src/lib.rs\x1b[0m\n");
        data.extend_from_slice(b"\x1b[1m+++ b/src/lib.rs\x1b[0m\n");
        data.extend_from_slice(b"\x1b[36m@@ -10,7 +10,7 @@ fn example() {\x1b[0m\n");
        for _ in 0..20 {
            counter += 1;
            data.extend_from_slice(
                format!("\x1b[31m-    let removed_{counter} = old_value();\x1b[0m\n").as_bytes(),
            );
            data.extend_from_slice(
                format!("\x1b[32m+    let added_{counter} = new_value();\x1b[0m\n").as_bytes(),
            );
            data.extend_from_slice(
                format!("     let context_{counter} = unchanged();\n").as_bytes(),
            );
        }
    }
    data
}

fn bench_feed(c: &mut Criterion) {
    let plain = plain_text_corpus();
    let dense = git_diff_like_corpus();

    let mut group = c.benchmark_group("vt_feed");

    group.throughput(Throughput::Bytes(plain.len() as u64));
    group.bench_function("plain_text", |b| {
        b.iter_batched(
            || Vt::new(50, 200, FG, BG),
            |mut vt| {
                vt.feed(black_box(&plain));
                black_box(vt);
            },
            BatchSize::PerIteration,
        );
    });

    group.throughput(Throughput::Bytes(dense.len() as u64));
    group.bench_function("dense_sgr_git_diff", |b| {
        b.iter_batched(
            || Vt::new(50, 200, FG, BG),
            |mut vt| {
                vt.feed(black_box(&dense));
                black_box(vt);
            },
            BatchSize::PerIteration,
        );
    });

    group.finish();
}

criterion_group!(benches, bench_feed);
criterion_main!(benches);
