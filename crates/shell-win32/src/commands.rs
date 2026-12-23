//! `ShellCommand` dispatcher.
//!
//! The backend implements [`CommandContext`]; the dispatcher clamps inputs and converts
//! per-command failures into diagnostics without panicking.

use shell_state::{AppEntryId, BarEdge, BarMode, DiagnosticEvent, ShellCommand, WindowKey};

/// Sink for executed shell commands.
///
/// `FocusWindow` here is the async fallback path; the UI input thread executes the
/// synchronous `focus_window_on_input_thread` fast path first.
pub trait CommandContext {
    fn focus_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent>;
    fn close_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent>;
    fn set_volume(&mut self, volume: f32) -> Result<(), DiagnosticEvent>;
    fn adjust_volume(&mut self, delta: f32) -> Result<(), DiagnosticEvent>;
    fn toggle_mute(&mut self) -> Result<(), DiagnosticEvent>;
    fn set_bar_mode(&mut self, mode: BarMode);
    fn set_bar_edge(&mut self, edge: BarEdge);
    fn launch_app(&mut self, id: AppEntryId) -> Result<(), DiagnosticEvent>;
    fn reload_theme(&mut self);
    fn shutdown(&mut self);
}

/// Clamps a finite volume value to `0.0..=1.0`; returns `None` for non-finite input.
pub fn clamp_volume(volume: f32) -> Option<f32> {
    volume.is_finite().then(|| volume.clamp(0.0, 1.0))
}

/// Executes one command, collecting any diagnostics produced while handling it.
pub fn dispatch(command: ShellCommand, context: &mut impl CommandContext) -> Vec<DiagnosticEvent> {
    let mut diagnostics = Vec::new();
    match command {
        ShellCommand::FocusWindow(key) => {
            if let Err(diagnostic) = context.focus_window(key) {
                diagnostics.push(diagnostic);
            }
        }
        ShellCommand::CloseWindow(key) => {
            if let Err(diagnostic) = context.close_window(key) {
                diagnostics.push(diagnostic);
            }
        }
        ShellCommand::SetVolume(volume) => match clamp_volume(volume) {
            Some(clamped) => {
                if let Err(diagnostic) = context.set_volume(clamped) {
                    diagnostics.push(diagnostic);
                }
            }
            None => diagnostics.push(DiagnosticEvent::now(
                shell_state::ErrorCode::EWin32AudioEndpoint,
                "Ignored SetVolume command with non-finite value",
                "cmd",
            )),
        },
        ShellCommand::AdjustVolume(delta) => {
            if !delta.is_finite() {
                diagnostics.push(DiagnosticEvent::now(
                    shell_state::ErrorCode::EWin32AudioEndpoint,
                    "Ignored AdjustVolume command with non-finite delta",
                    "cmd",
                ));
            } else if let Err(diagnostic) = context.adjust_volume(delta) {
                diagnostics.push(diagnostic);
            }
        }
        ShellCommand::ToggleMute => {
            if let Err(diagnostic) = context.toggle_mute() {
                diagnostics.push(diagnostic);
            }
        }
        ShellCommand::SetBarMode(mode) => context.set_bar_mode(mode),
        ShellCommand::SetBarEdge(edge) => context.set_bar_edge(edge),
        ShellCommand::LaunchApp(id) => {
            if let Err(diagnostic) = context.launch_app(id) {
                diagnostics.push(diagnostic);
            }
        }
        ShellCommand::ReloadTheme => context.reload_theme(),
        ShellCommand::Shutdown => context.shutdown(),
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    use shell_state::WindowHandle;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct TestContext {
        log: Rc<RefCell<Vec<String>>>,
    }

    impl CommandContext for TestContext {
        fn focus_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push(format!("focus:{}", key.hwnd.0));
            Ok(())
        }
        fn close_window(&mut self, key: WindowKey) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push(format!("close:{}", key.hwnd.0));
            Ok(())
        }
        fn set_volume(&mut self, volume: f32) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push(format!("volume:{volume}"));
            Ok(())
        }
        fn adjust_volume(&mut self, delta: f32) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push(format!("adjust:{delta}"));
            Ok(())
        }
        fn toggle_mute(&mut self) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push("mute".to_string());
            Ok(())
        }
        fn set_bar_mode(&mut self, mode: BarMode) {
            self.log.borrow_mut().push(format!("mode:{mode}"));
        }
        fn set_bar_edge(&mut self, edge: BarEdge) {
            self.log.borrow_mut().push(format!("edge:{edge}"));
        }
        fn launch_app(&mut self, id: AppEntryId) -> Result<(), DiagnosticEvent> {
            self.log.borrow_mut().push(format!("launch:{}", id.0));
            Ok(())
        }
        fn reload_theme(&mut self) {
            self.log.borrow_mut().push("reload".to_string());
        }
        fn shutdown(&mut self) {
            self.log.borrow_mut().push("shutdown".to_string());
        }
    }

    #[test]
    fn dispatches_every_command_to_context() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut context = TestContext {
            log: Rc::clone(&log),
        };
        let key = WindowKey::new(WindowHandle(11), 1, 2);

        let diagnostics = dispatch(ShellCommand::FocusWindow(key), &mut context);
        assert!(diagnostics.is_empty());
        let _ = dispatch(ShellCommand::SetVolume(2.5), &mut context);
        let _ = dispatch(ShellCommand::AdjustVolume(-0.05), &mut context);
        let _ = dispatch(ShellCommand::ToggleMute, &mut context);
        let _ = dispatch(ShellCommand::CloseWindow(key), &mut context);
        let _ = dispatch(ShellCommand::SetBarMode(BarMode::AppBar), &mut context);
        let _ = dispatch(ShellCommand::SetBarEdge(BarEdge::Bottom), &mut context);
        let _ = dispatch(ShellCommand::LaunchApp(AppEntryId(4)), &mut context);
        let _ = dispatch(ShellCommand::ReloadTheme, &mut context);
        let _ = dispatch(ShellCommand::Shutdown, &mut context);

        let entries = log.borrow().clone();
        assert_eq!(entries[0], "focus:11");
        assert_eq!(entries[1], "volume:1");
        assert_eq!(entries[2], "adjust:-0.05");
        assert_eq!(entries[3], "mute");
        assert_eq!(entries[4], "close:11");
        assert_eq!(entries[5], "mode:appbar");
        assert_eq!(entries[6], "edge:bottom");
        assert_eq!(entries[7], "launch:4");
        assert_eq!(entries[8], "reload");
        assert_eq!(entries[9], "shutdown");
    }

    #[test]
    fn non_finite_volume_commands_are_rejected_with_diagnostics() {
        let mut context = TestContext::default();
        let diagnostics = dispatch(ShellCommand::SetVolume(f32::NAN), &mut context);
        assert_eq!(diagnostics.len(), 1);
        let diagnostics = dispatch(ShellCommand::AdjustVolume(f32::INFINITY), &mut context);
        assert_eq!(diagnostics.len(), 1);
        assert!(context.log.borrow().is_empty());
        assert_eq!(clamp_volume(0.25), Some(0.25));
        assert_eq!(clamp_volume(-3.0), Some(0.0));
        assert_eq!(clamp_volume(3.0), Some(1.0));
        assert_eq!(clamp_volume(f32::NAN), None);
    }
}
