//! The window on Windows. It sleeps until there is input, news from the laptop, or a time to look again, and draws only what changed.
use crate::{
    app::{App, Seen},
    config,
    hw::Hardware,
    log,
    paint::{Card, Painter, SIDE},
    tray,
    win,
};
use egui::{ClippedPrimitive, Context, ViewportBuilder, ViewportId, ViewportInfo};
use std::{
    cell::OnceCell,
    process::Command,
    rc::Rc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{MB_ICONERROR, MSG, MessageBoxW, WM_APP},
    },
    core::{HSTRING, w},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoop, EventLoopProxy},
    platform::windows::{EventLoopBuilderExtWindows, WindowAttributesExtWindows},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowId},
};

/// The tray sends this when a key changed the settings.
pub const LOOK_AGAIN: u32 = WM_APP + 1;

#[derive(Debug)]
enum Call {
    /// A background thread has news.
    News,
    /// The settings file changed.
    Settings,
}

struct Open {
    window: Window,
    hwnd: HWND,
    state: egui_winit::State,
    info: ViewportInfo,
    painter: Painter,
    app: App,
    /// Something changed that isn't drawn yet.
    stale: bool,
    /// The next call to draw is the app's own wish, not Windows'.
    asked: bool,
    /// When an animation goes on.
    next: Option<Instant>,
    drawn: Instant,
    /// The screen can't show pictures faster than this.
    pace: Duration,
    seen: Seen,
    looked: Instant,
}

struct Host {
    ctx: Context,
    call: EventLoopProxy<Call>,
    /// What the window is made of, until it is there.
    parts: Option<(ViewportBuilder, Box<dyn Hardware>, JoinHandle<windows::core::Result<Card>>)>,
    open: Option<Open>,
    failed: Option<String>,
}

/// Runs until the window is closed.
pub fn run(view: ViewportBuilder, hardware: Box<dyn Hardware>) {
    // The slowest part, so it starts first and runs beside the rest.
    let card = thread::spawn(Card::open);
    let mut builder = EventLoop::<Call>::with_user_event();
    let hook = Rc::new(OnceCell::<EventLoopProxy<Call>>::new());
    let ring = hook.clone();
    builder.with_msg_hook(move |m| {
        let ours = unsafe { &*m.cast::<MSG>() }.message == LOOK_AGAIN;
        if ours && let Some(c) = ring.get() {
            _ = c.send_event(Call::Settings);
        }
        ours
    });
    let ran = builder.build().and_then(|events| {
        // The mouse would wake the window twice for every move.
        events.listen_device_events(DeviceEvents::Never);
        _ = hook.set(events.create_proxy());
        let mut host = Host { ctx: Context::default(), call: events.create_proxy(), parts: Some((view, hardware, card)), open: None, failed: None };
        events.run_app(&mut host)?;
        Ok(host.failed)
    });
    if let Some(e) = ran.unwrap_or_else(|e| Some(e.to_string())) {
        log::write(format!("no window: {e}"));
        unsafe { MessageBoxW(None, &HSTRING::from(format!("The window can't open: {e}")), w!("Aileron"), MB_ICONERROR) };
    }
}

impl Host {
    fn start(&mut self, events: &ActiveEventLoop) -> Result<Open, String> {
        let (view, hardware, card) = self.parts.take().ok_or("it was open before")?;
        // Shown once there is a picture in it, or it would flash.
        let how = egui_winit::create_winit_window_attributes(&self.ctx, view.with_visible(false)).with_drag_and_drop(false);
        let window = events.create_window(how).map_err(|e| e.to_string())?;
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as _),
            _ => return Err("it has no handle".into()),
        };
        win::dress_icons(hwnd);
        win::hide_buttons(hwnd);
        let call = self.call.clone();
        let mut app = App::new(&self.ctx, config::file(), hardware, Box::new(move || _ = call.send_event(Call::News)));
        // Windows draws the blur, so the glass costs the app nothing.
        app.glass = win::glass(hwnd);
        let state = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(SIDE));
        let card = card.join().map_err(|_| "the graphics driver crashed")?.map_err(|e| e.message())?;
        let painter = Painter::new(card, hwnd, window.inner_size().into()).map_err(|e| e.message())?;
        let hertz = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).unwrap_or(60_000).clamp(30_000, 120_000);
        Ok(Open { window, hwnd, state, info: ViewportInfo::default(), painter, app, stale: true, asked: false, next: None, drawn: Instant::now(), pace: Duration::from_secs_f64(1000.0 / hertz as f64), seen: Seen::InFront, looked: Instant::now() })
    }
}

impl Open {
    fn draw(&mut self, ctx: &Context, events: &ActiveEventLoop) -> windows::core::Result<()> {
        self.stale = false;
        self.next = None;
        self.drawn = Instant::now();
        let mut input = self.state.take_egui_input(&self.window);
        egui_winit::update_viewport_info(&mut self.info, ctx, &self.window, false);
        input.viewports.insert(ViewportId::ROOT, self.info.take());
        let app = &mut self.app;
        let mut out = ctx.run_ui(input, |ui| app.draw(ui));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let mut asked = vec![];
        for (_, v) in out.viewport_output {
            egui_winit::process_viewport_commands(ctx, &mut self.info, v.commands, &self.window, &mut asked);
            self.next = Instant::now().checked_add(v.repaint_delay).filter(|_| v.repaint_delay < Duration::from_secs(3600));
        }
        if self.info.close_requested() {
            events.exit();
        }
        let picture: Vec<ClippedPrimitive> = ctx.tessellate(out.shapes, out.pixels_per_point);
        self.painter.paint(&picture, out.pixels_per_point, self.app.back(), &mut out.textures_delta).map(drop)
    }

    /// Finds out whether anyone can see the window. Moving the mouse gets here often, so it only looks now and then.
    fn look(&mut self) {
        if self.looked.elapsed() > Duration::from_millis(400) || self.stale && self.seen == Seen::Not {
            self.seen = win::seen(self.hwnd);
            self.looked = Instant::now();
        }
    }
}

impl ApplicationHandler<Call> for Host {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        let first = self.start(events).and_then(|mut o| {
            o.app.tick(Seen::InFront);
            o.draw(&self.ctx, events).map_err(|e| e.message())?;
            o.window.set_visible(true);
            tray::come_forward(o.hwnd);
            Ok(o)
        });
        match first {
            Ok(o) => {
                log::write(format!("window on the screen {} ms after the program was started", win::age().as_millis()));
                self.open = Some(o);
            }
            Err(e) => {
                self.failed = Some(e);
                events.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, call: Call) {
        if let Some(o) = &mut self.open {
            o.stale |= match call {
                Call::News => o.app.tick(o.seen),
                Call::Settings => o.app.reload(),
            };
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(o) = &mut self.open else { return };
        match event {
            WindowEvent::RedrawRequested => {
                if o.window.is_minimized() == Some(true) {
                    return;
                }
                // Windows lost what was there.
                if !std::mem::take(&mut o.asked) {
                    o.painter.forget();
                }
                if let Err(e) = o.draw(&self.ctx, events) {
                    // The graphics driver was updated or crashed. A fresh start is the simplest way to get everything back.
                    log::write(format!("the picture is lost: {e:?}"));
                    if win::age() > Duration::from_secs(10) {
                        o.app.close(true);
                        _ = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--window").spawn());
                        std::process::exit(0);
                    }
                    events.exit();
                }
            }
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Destroyed => {}
            event => {
                if let WindowEvent::Resized(size) = event {
                    if let Err(e) = o.painter.resize(size.into()) {
                        log::write(format!("couldn't follow the window's size: {e:?}"));
                    }
                    if size.width == 0 {
                        o.seen = Seen::Not;
                        win::slim();
                    }
                    o.stale = true;
                    // Said right away, because Windows takes over the loop while the user drags an edge.
                    o.asked = true;
                    o.window.request_redraw();
                }
                if matches!(event, WindowEvent::Focused(true)) {
                    o.seen = Seen::InFront;
                    o.stale |= o.app.reload();
                }
                o.stale |= o.state.on_window_event(&o.window, &event).repaint;
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let Some(o) = &mut self.open else { return };
        o.look();
        o.stale |= o.app.tick(o.seen);
        let now = Instant::now();
        o.stale |= o.next.is_some_and(|n| n <= now);
        let mut wake = o.app.rest(o.seen).map(|r| now + r);
        let mut by = |at: Instant| wake = Some(wake.map_or(at, |w| w.min(at)));
        if o.seen == Seen::Not {
            // Nothing tells the window that others moved off it. A minimized one is told.
            if o.window.is_minimized() != Some(true) {
                by(now + Duration::from_secs(1));
            }
        } else if o.stale {
            let ready = o.drawn + o.pace;
            if ready <= now {
                o.asked = true;
                o.window.request_redraw();
            } else {
                by(ready);
            }
        } else if let Some(n) = o.next {
            by(n);
        }
        events.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(o) = &mut self.open {
            o.app.close(false);
        }
    }
}
