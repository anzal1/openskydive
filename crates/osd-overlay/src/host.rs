//! Native overlay windows: Rune's `App::overlay` gives a non-activating `NSPanel` on macOS, a
//! layer-shell surface on Wayland, an override-redirect window on X11 and `WS_EX_NOACTIVATE` on
//! Windows. Pointer input is `OverlayInput::Regions`: clicks fall through everywhere except the
//! elements the views mark `.hit()` (the island's buttons).

use crate::model::OverlayModel;
use crate::theme::{FAMILIES, FONTS};
use crate::view::{Action, ActionSink, OverlayState, bar_edit, view};
use rune::{
    App, AppSpec, DisplayTarget, KeyPolicy, OverlayHandle, OverlayInput, OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec,
    RunOptions, WindowOptions, WindowSpec,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Handles to every display's overlay. Clone freely; send from any thread.
#[derive(Clone)]
pub struct OverlayHost {
    handles: Arc<Vec<OverlayHandle<OverlayState>>>,
    /// Which overlay carries the island (and so the command bar).
    island: usize,
    /// True while the command bar needs the keyboard.
    keys: Arc<AtomicBool>,
}

impl OverlayHost {
    /// Change the model on every display's overlay, then redraw.
    pub fn apply(&self, f: impl Fn(&mut OverlayModel) + Clone + Send + Sync + 'static) {
        for h in self.handles.iter() {
            let f = f.clone();
            h.update(move |s, _| f(&mut s.model));
        }
    }

    /// The hotkey: open the typed command bar on the island's display and take the keyboard for it
    /// (a non-activating panel: the app you were in stays active).
    pub fn open_bar(&self) {
        let flag = self.keys.clone();
        if let Some(h) = self.handles.get(self.island) {
            h.update(move |s, _| {
                s.bar = bar_edit("", true);
                s.esc_at = None;
                s.model.open_bar();
                flag.store(true, Ordering::SeqCst);
            });
            h.show();
            h.request_keys();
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
        let keys = Arc::new(AtomicBool::new(false));
        let mut island = 0;
        for (i, d) in displays.iter().enumerate() {
            let mut state = OverlayState::new(sink.clone());
            state.keys_flag = Some(keys.clone());
            let scale = d.scale as f32;
            state.origin = (d.position.0 as f32 / scale.max(1.0), d.position.1 as f32 / scale.max(1.0));
            state.carries_island = d.primary || (i == 0 && !displays.iter().any(|x| x.primary));
            if state.carries_island {
                island = i;
            }
            let target = d.id.clone().map_or(DisplayTarget::Primary, DisplayTarget::Id);
            let spec = OverlaySpec::new("openskydive overlay", (800.0, 600.0), view)
                .options(OverlayOptions {
                    display: target,
                    placement: Some(OverlayPlacement::FullScreen),
                    level: OverlayLevel::AboveStatus,
                    input: OverlayInput::Regions,
                    // Only the command bar types; showing never takes the keys by itself.
                    keys: KeyPolicy::OnDemand,
                    // Native best effort. The window number is what screen capture filters on.
                    exclude_from_capture: true,
                    prewarm: true,
                    ..Default::default()
                })
                .on_created(move |created| eprintln!("overlay {i} created: {created:?}"));
            handles.push(app.overlay(spec, state));
        }
        let host = OverlayHost { handles: Arc::new(handles), island, keys };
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
        let mut held = false;
        loop {
            std::thread::sleep(Duration::from_millis(33));
            // Hand the keyboard back the moment the bar no longer needs it.
            let wanted = host.keys.load(Ordering::SeqCst);
            if held
                && !wanted
                && let Some(h) = host.handles.get(host.island)
            {
                h.release_keys();
            }
            held = wanted;
            for h in host.handles.iter() {
                h.update_if(move |s, _| {
                    s.wave_t = start.elapsed().as_secs_f32();
                    let moved = s.model.tick(Instant::now());
                    if let Some(k) = &s.keys_flag
                        && s.carries_island
                    {
                        k.store(s.model.bar_active(), Ordering::SeqCst);
                    }
                    moved || matches!(s.model.island(), crate::model::Island::Listening { .. })
                });
            }
        }
    });
}
