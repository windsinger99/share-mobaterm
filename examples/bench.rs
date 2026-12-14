use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use std::time::Instant;

struct Noop;
impl EventListener for Noop {
    fn send_event(&self, _event: Event) {}
}
struct Size;
impl Dimensions for Size {
    fn total_lines(&self) -> usize { 50 }
    fn screen_lines(&self) -> usize { 50 }
    fn columns(&self) -> usize { 200 }
}

fn main() {
    let mut term = Term::new(Config::default(), &Size, Noop);
    let mut processor: Processor = Processor::new();
    // ANSI 색상 + 한글 섞인 10MB 출력
    let line = "\x1b[32muser@nas\x1b[0m:\x1b[34m~/docker\x1b[0m$ ls -la 파일목록 테스트 1234567890\r\n";
    let mut data = Vec::new();
    while data.len() < 10 * 1024 * 1024 {
        data.extend_from_slice(line.as_bytes());
    }
    let start = Instant::now();
    for &byte in &data {
        processor.advance(&mut term, byte);
    }
    let elapsed = start.elapsed();
    println!(
        "parsed {:.1} MB in {:?} ({:.0} MB/s)",
        data.len() as f64 / 1_048_576.0,
        elapsed,
        data.len() as f64 / 1_048_576.0 / elapsed.as_secs_f64()
    );
}
