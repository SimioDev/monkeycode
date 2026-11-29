use criterion::{Criterion, criterion_group, criterion_main};
use std::time::{Duration, Instant};

const OFFSET: u64 = 900_000_000;
const ROWS: u16 = 24;
const COLS: u16 = 80;

fn echo_round_trip(
    pty: &mut monkeyshell_pty::Pty,
    vt: &mut monkeyshell_vt::Vt,
    counter: u64,
) -> Duration {
    let value = OFFSET + counter;
    let marker = format!("MONKEYSHELL_BENCH_{value}");
    let command = format!("echo MONKEYSHELL_BENCH_$(({OFFSET}+{counter}))\n");

    let start = Instant::now();
    pty.write(command.as_bytes()).unwrap();

    let deadline = start + Duration::from_secs(5);
    let mut buf = [0u8; 4096];
    loop {
        if let Ok(n) = pty.read(&mut buf) {
            vt.feed(&buf[..n]);
        }
        let found = (0..ROWS).any(|row| {
            let line: String = (0..COLS).map(|col| vt.cell(row, col).c).collect();
            line.contains(&marker)
        });
        if found {
            return start.elapsed();
        }
        if Instant::now() > deadline {
            panic!("shell round trip never completed for marker {marker}");
        }
    }
}

fn bench_pty_vt_latency(c: &mut Criterion) {
    let mut pty = monkeyshell_pty::Pty::spawn(ROWS, COLS).unwrap();
    let mut vt = monkeyshell_vt::Vt::new(
        ROWS,
        COLS,
        monkeyshell_vt::Rgb {
            r: 0xd3,
            g: 0xd7,
            b: 0xcf,
        },
        monkeyshell_vt::Rgb {
            r: 0x00,
            g: 0x00,
            b: 0x00,
        },
    );
    let mut counter: u64 = 0;

    counter += 1;
    let _ = echo_round_trip(&mut pty, &mut vt, counter);

    let mut group = c.benchmark_group("pty_vt_round_trip");
    group.sample_size(20);
    group.bench_function("echo_roundtrip", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                counter += 1;
                total += echo_round_trip(&mut pty, &mut vt, counter);
            }
            total
        });
    });
    group.finish();
}

criterion_group!(benches, bench_pty_vt_latency);
criterion_main!(benches);
