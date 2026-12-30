//! What the window costs, apart from the graphics driver: memory, and the time for one picture at the laptop's 250% scaling.
use aileron::{app::{App, Screen, Seen}, hw::Sim};
use egui::{Context, Event, RawInput, Rect, epaint::Primitive, pos2, vec2};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Relaxed);
        MADE.fetch_add(1, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_picture_is_cheap() {
    let start = Instant::now();
    let ctx = Context::default();
    let path = std::env::temp_dir().join("aileron-cost.toml");
    _ = std::fs::remove_file(&path);
    let mut app = App::new(&ctx, path, Box::new(Sim::default()), Box::new(|| {}));
    let mut textures = 0usize;
    let mut frame = |app: &mut App, events: Vec<Event>| {
        let mut input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1180.0, 720.0))), max_texture_side: Some(2048), events, ..Default::default() };
        input.viewports.get_mut(&input.viewport_id).unwrap().native_pixels_per_point = Some(2.5);
        app.tick(Seen::InFront);
        let mut out = ctx.run_ui(input, |ui| app.draw(ui));
        for d in std::mem::take(&mut out.textures_delta.set).into_values().flatten() {
            let [w, h] = d.image.resolution();
            textures += if d.pos.is_none() { w * h * 4 } else { 0 };
        }
        out.textures_delta.free.clear();
        let p = ctx.tessellate(out.shapes, out.pixels_per_point);
        p.iter().map(|p| if let Primitive::Mesh(m) = &p.primitive { m.vertices.len() } else { 0 }).sum::<usize>()
    };
    frame(&mut app, vec![]);
    println!("first picture after {:.1} ms", start.elapsed().as_secs_f32() * 1000.0);
    for (name, screen) in [("dashboard", Screen::Dashboard), ("modes", Screen::Modes), ("fans", Screen::Fans), ("storage", Screen::Storage), ("keys", Screen::Keys), ("settings", Screen::Settings)] {
        app.screen = screen;
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        let (start, made) = (Instant::now(), MADE.load(Relaxed));
        let mut corners = 0;
        for i in 0..200 {
            corners = frame(&mut app, vec![Event::PointerMoved(pos2(300.0 + i as f32 * 3.0, 300.0))]);
        }
        println!("{name}: {:.3} ms a picture, {corners} corners, {} allocations", start.elapsed().as_secs_f32() * 1000.0 / 200.0, (MADE.load(Relaxed) - made) / 200);
    }
    let start = Instant::now();
    for level in 0..50 {
        std::hint::black_box(aileron::island::draw(&aileron::island::Say::volume(level * 2, false, [98, 218, 221]), 2.5));
    }
    println!("pop-out: {:.2} ms", start.elapsed().as_secs_f32() * 1000.0 / 50.0);
    println!("memory in use {:.1} MB, sent to the graphics card {:.1} MB", LIVE.load(Relaxed) as f32 / 1e6, textures as f32 / 1e6);
}
