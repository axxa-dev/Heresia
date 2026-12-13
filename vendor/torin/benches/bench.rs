pub mod support;

use criterion::BatchSize;
use hotpath::criterion::{
    Criterion,
    criterion_group,
    criterion_main,
};

use crate::support::{
    BenchmarkConfig,
    BenchmarkInput,
};

fn criterion_benchmark(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("benchmarks");

    for config in BenchmarkConfig::all() {
        group.significance_level(0.05).sample_size(config.sample);
        group.bench_function(config.name(), |bencher| {
            bencher.iter_batched_ref(
                || config.prepare(),
                BenchmarkInput::run,
                BatchSize::PerIteration,
            );
        });
    }

    const REPEATED_BRANCHES: usize = 128;
    group.sample_size(100);
    group.bench_function(
        format!("distant-branches-{REPEATED_BRANCHES}-sparse-loop"),
        |bencher| {
            let update = BenchmarkConfig::prepare_steady_distant_branches(REPEATED_BRANCHES);
            bencher.iter(update);
        },
    );
}

criterion_group!(benches, criterion_benchmark);
criterion_main!(benches);
