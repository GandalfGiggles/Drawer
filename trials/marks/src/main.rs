//! The trial of stage 1: brush marks drawn on the processor against drawn on the graphics chip.
//! Opens no window. Run it again on another computer with `scripts\trial.ps1`.

mod cpu;
mod gpu;
mod path;

use std::time::{Duration, Instant};

use path::{Case, Kind};

const FRAME: Duration = Duration::from_micros(6250);

/// The three times of a frame, in milliseconds.
#[derive(Clone, Copy)]
pub struct Times {
    /// Until the processor was free again.
    pub processor: f64,
    /// Until the picture was finished.
    pub finished: f64,
    /// How long the graphics chip was busy, if it can say so.
    pub graphics: Option<f64>,
}

fn main() {
    let mut frames = 160;
    let mut software = false;
    let mut threads = 4;
    let mut sizes = vec![10.0, 50.0, 200.0, 500.0, 1000.0];
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        match word.as_str() {
            "--software" => software = true,
            "--frames" => frames = words.next().and_then(|n| n.parse().ok()).expect("a number"),
            "--threads" => threads = words.next().and_then(|n| n.parse().ok()).expect("a number"),
            "--sizes" => {
                let list = words.next().expect("sizes, with commas between");
                sizes = list.split(',').map(|n| n.parse().expect("a number")).collect();
            }
            other => panic!("don't know {other}"),
        }
    }
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    println!("Graphics that Windows offers to a program:");
    for adapter in pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all())) {
        let info = adapter.get_info();
        println!("  {} ({}, {:?})", info.name, info.backend, info.device_type);
    }
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: software,
        ..Default::default()
    }))
    .expect("no graphics");
    println!("Used: {}, {threads} threads for brushes\n", adapter.get_info().name);
    let mut gpu = gpu::Gpu::new(&adapter);

    println!("Milliseconds for a frame. cpu: until the processor was free again. done: until the");
    println!("picture was finished. gpu: how long the graphics chip was busy.\n");
    println!(
        "{:<18}{:>6} | {:^40} | {:^40}",
        "", "marks", "on the processor", "on the graphics chip"
    );
    let head = format!("{:>8}{:>8}{:>8}{:>8}{:>8}", "cpu", "99%", "done", "99%", "gpu");
    println!("{:<18}{:>6} | {head} | {head} |", "brush", "/frame");
    for kind in [Kind::Ink, Kind::Soft, Kind::Textured] {
        for &size in &sizes {
            let case = Case { kind, size };
            let strokes = path::frames(case, frames);
            let marks = strokes.iter().map(Vec::len).sum::<usize>() as f64 / frames as f64;

            let mut canvas = cpu::Canvas::new(kind);
            gpu.clear(kind);
            let on_cpu = replay(&strokes, |marks| {
                let begun = Instant::now();
                let patches = pool.install(|| canvas.draw(marks));
                gpu.show_patches(patches, begun)
            });
            gpu.clear(kind);
            let on_gpu = replay(&strokes, |marks| gpu.draw_marks(marks));
            let name = format!("{kind:?} {size} px");
            print!("{name:<18}{marks:>6.1} |");
            for times in [&on_cpu, &on_gpu] {
                let average = |part: fn(&Times) -> f64| {
                    times.iter().map(part).sum::<f64>() / times.len() as f64
                };
                print!(
                    " {:>8.2}{:>8.2}{:>8.2}{:>8.2}{:>8.2} |",
                    average(|t| t.processor),
                    slowest_hundredth(times.iter().map(|t| t.processor)),
                    average(|t| t.finished),
                    slowest_hundredth(times.iter().map(|t| t.finished)),
                    average(|t| t.graphics.unwrap_or(f64::NAN)),
                );
            }
            println!();
            if size == 200.0 && !software {
                let difference = gpu.compare(&canvas);
                println!("{:<22}biggest difference between the two pictures: {difference}/255", "");
            }
        }
    }
    println!("\nGetting pixels back from the graphics chip, for undo and saving:");
    for tiles in [30, 300] {
        println!("  {tiles} tiles: {:.2} ms", gpu.read_back(tiles));
    }
}

/// One picture for every refresh at 160 Hz, as the app would do it. Without the pauses the chips
/// would run faster than they do in real use.
fn replay(strokes: &[Vec<path::Mark>], mut draw: impl FnMut(&[path::Mark]) -> Times) -> Vec<Times> {
    let mut times = Vec::new();
    let mut next = Instant::now();
    for (i, marks) in strokes.iter().enumerate() {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let time = draw(marks);
        // The first frames load things.
        if i >= (strokes.len() / 4).min(10) {
            times.push(time);
        }
        next = (next + FRAME).max(Instant::now());
    }
    times
}

fn slowest_hundredth(times: impl Iterator<Item = f64>) -> f64 {
    let mut times: Vec<f64> = times.collect();
    times.sort_by(f64::total_cmp);
    times[(times.len() * 99).div_ceil(100) - 1]
}
