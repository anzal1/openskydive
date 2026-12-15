//! Native overlay windows: Rune's `App::overlay` gives a non-activating `NSPanel` on macOS, a
//! layer-shell surface on Wayland, an override-redirect window on X11 and `WS_EX_NOACTIVATE` on
//! Windows. Pointer input is `OverlayInput::Regions`: clicks fall through everywhere except the
//! elements the views mark `.hit()` (the island's buttons).

use crate::model::OverlayModel;
use crate::theme::{FAMILIES, FONTS};
use crate::view::{Action, ActionSink, OverlayState, view};
use rune::{
    App, AppSpec, DisplayTarget, OverlayHandle, OverlayInput, OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec, RunOptions,
    WindowOptions, WindowSpec,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Handles to every display's overlay. Clone freely; send from any thread.
#[derive(Clone)]
pub struct OverlayHost {
    handles: Arc<Vec<OverlayHandle<OverlayState>>>,
}

impl OverlayHost {
    /// Change the model on every display's overlay, then redraw.
    pub fn apply(&self, f: impl Fn(&mut OverlayModel) + Clone + Send + Sync + 'static) {
        for h in self.handles.iter() {
            let f = f.clone();
            h.update(move |s, _| f(&mut s.model));
        }
    }

    pub fn show(&self) {
        self.handles.iter().for_each(|h| h.show());
    }

    pub fn hide(&self) {
        self.handles.iter().for_each(|h| h.hide());
    }

    /// Native window numbers (a CGWindowID on macOS), for the capture filter. They can be `None`
    /// until the platform has registered the window; ask again after the first frame.
    pub fn window_numbers(&self) -> Vec<Option<u32>> {
        self.handles.iter().map(|h| h.window_number()).collect()
    }
}

fn app_spec() -> AppSpec<OverlayState> {
    AppSpec { fonts: FONTS, families: FAMILIES, ..AppSpec::new("openskydive overlay", (800.0, 600.0), OverlayState::silent, view) }
}

/// Run the overlay until the process ends. `setup` gets the host once the windows exist and may
/// spawn threads that feed it; `on_action` hears the island's buttons.
pub fn run(on_action: impl Fn(Action) + Send + Sync + 'static, setup: impl FnOnce(OverlayHost) + 'static) {
    let sink: ActionSink = Arc::new(on_action);
    rune::run_windows_with(RunOptions { accessory: true }, move |displays| {
        let mut app = App::new(app_spec()).windowless();
        let mut handles = Vec::new();
        for (i, d) in displays.iter().enumerate() {
            let mut state = OverlayState::new(sink.clone());
            let scale = d.scale as f32;
            state.origin = (d.position.0 as f32 / scale.max(1.0), d.position.1 as f32 / scale.max(1.0));
            state.carries_island = d.primary || (i == 0 && !displays.iter().any(|x| x.primary));
            let target = d.id.clone().map_or(DisplayTarget::Primary, DisplayTarget::Id);
            let spec = OverlaySpec::new("openskydive overlay", (800.0, 600.0), view)
                .options(OverlayOptions {
                    display: target,
                    placement: Some(OverlayPlacement::FullScreen),
                    level: OverlayLevel::AboveStatus,
                    input: OverlayInput::Regions,
                    // Native best effort. The window number is what screen capture filters on.
                    exclude_from_capture: true,
                    prewarm: true,
                    ..Default::default()
                })
                .on_created(move |created| eprintln!("overlay {i} created: {created:?}"));
            handles.push(app.overlay(spec, state));
        }
        let host = OverlayHost { handles: Arc::new(handles) };
        host.show();
        ticker(host.clone());
        setup(host);
        vec![WindowSpec::from_app("overlay", app).options(WindowOptions::default().transparent(true))]
    });
}

/// 30 Hz while something moves (the listening wave, the countdown), idle otherwise.
fn ticker(host: OverlayHost) {
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(33));
            for h in host.handles.iter() {
                h.update_if(move |s, _| {
                    s.wave_t = start.elapsed().as_secs_f32();
                    let moved = s.model.tick(Instant::now());
                    moved || matches!(s.model.island(), crate::model::Island::Listening { .. })
                });
            }
        }
    });
}
