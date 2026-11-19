//! The window without a GPU: egui draws into a CPU buffer (hdrshot-egui-backend, egui's
//! software rasterizer) and softbuffer copies it to the window. A GPU backend kept 145 MB
//! (NVIDIA OpenGL driver) or 350 MB (DirectX 12) for this simple UI; this keeps the process
//! small. Frames are drawn only on input, on `request_repaint` (downloads, joins) and while
//! something animates.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

pub trait App {
    fn ui(&mut self, ui: &mut egui::Ui);
}

pub struct Options {
    pub title: String,
    pub size: (f64, f64),
    pub min_size: (f64, f64),
}

struct Runner<A: App, F: FnOnce(&egui::Context) -> A> {
    options: Options,
    make: Option<F>,
    app: Option<A>,
    ctx: egui::Context,
    proxy: EventLoopProxy<()>,
    window: Option<Arc<Window>>,
    state: Option<egui_winit::State>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    renderer: EguiSoftwareRender,
    next_frame: Option<Instant>,
}

impl<A: App, F: FnOnce(&egui::Context) -> A> Runner<A, F> {
    fn paint(&mut self) {
        let (Some(window), Some(state), Some(surface), Some(app)) = (
            self.window.clone(),
            self.state.as_mut(),
            self.surface.as_mut(),
            self.app.as_mut(),
        ) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };

        let input = state.take_egui_input(&window);
        let out = self.ctx.run_ui(input, |ui| app.ui(ui));
        state.handle_platform_output(&window, out.platform_output);
        let primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);

        if surface.resize(w, h).is_ok() {
            if let Ok(mut buffer) = surface.buffer_mut() {
                // softbuffer's pixels are 0x00RRGGBB u32s: little-endian bytes B, G, R, _.
                let pixels: &mut [[u8; 4]] = unsafe {
                    std::slice::from_raw_parts_mut(
                        buffer.as_mut_ptr() as *mut [u8; 4],
                        buffer.len(),
                    )
                };
                let mut target = BufferMutRef::new(pixels, w.get() as usize, h.get() as usize);
                self.renderer.render(
                    &mut target,
                    &primitives,
                    &out.textures_delta,
                    out.pixels_per_point,
                );
                let _ = buffer.present();
            }
        }

        // When egui wants the next frame (animations, spinners).
        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        self.next_frame = if delay.is_zero() {
            window.request_redraw();
            None
        } else if delay < Duration::from_secs(3600) {
            Some(Instant::now() + delay)
        } else {
            None
        };
    }
}

impl<A: App, F: FnOnce(&egui::Context) -> A> ApplicationHandler<()> for Runner<A, F> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(&self.options.title)
            .with_inner_size(winit::dpi::LogicalSize::new(
                self.options.size.0,
                self.options.size.1,
            ))
            .with_min_inner_size(winit::dpi::LogicalSize::new(
                self.options.min_size.0,
                self.options.min_size.1,
            ));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = window.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    crate::single::set_window(w.hwnd.get());
                }
            }
        }
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer");
        self.surface = Some(softbuffer::Surface::new(&context, window.clone()).expect("surface"));
        self.state = Some(egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(4096),
        ));
        // Background threads (downloads, joins) call ctx.request_repaint(): wake the loop.
        let proxy = self.proxy.clone();
        self.ctx.set_request_repaint_callback(move |info| {
            let proxy = proxy.clone();
            if info.delay.is_zero() {
                let _ = proxy.send_event(());
            } else if info.delay < Duration::from_secs(60) {
                std::thread::spawn(move || {
                    std::thread::sleep(info.delay);
                    let _ = proxy.send_event(());
                });
            }
        });
        if let Some(make) = self.make.take() {
            self.app = Some(make(&self.ctx));
        }
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let (Some(window), Some(state)) = (self.window.clone(), self.state.as_mut()) else {
            return;
        };
        let response = state.on_window_event(&window, &event);
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.paint(),
            _ => {
                if response.repaint {
                    window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _event: ()) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        match self.next_frame {
            Some(t) if Instant::now() >= t => {
                self.next_frame = None;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

pub fn run<A: App, F: FnOnce(&egui::Context) -> A>(
    options: Options,
    make: F,
) -> Result<(), String> {
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let mut runner = Runner {
        options,
        make: Some(make),
        app: None,
        ctx: egui::Context::default(),
        proxy: event_loop.create_proxy(),
        window: None,
        state: None,
        surface: None,
        // Caching keeps the last frame's unchanged parts; repaints after input stay cheap.
        renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(true),
        next_frame: None,
    };
    event_loop.run_app(&mut runner).map_err(|e| e.to_string())
}
