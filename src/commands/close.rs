use crate::Ctx;
use crate::commands::reorder;
use crate::niri::NiriClient;
use anyhow::{Context, Result};
use niri_ipc::Action;
use std::thread::sleep;
use std::time::Duration;

const CLOSE_POLL_INTERVAL: Duration = Duration::from_millis(20);
const CLOSE_POLL_ATTEMPTS: u32 = 10;

pub fn close<C: NiriClient>(ctx: &mut Ctx<C>) -> Result<()> {
    let windows = ctx.socket.get_windows()?;
    let focused_id = windows
        .iter()
        .find(|w| w.is_focused)
        .context("No window focused")?
        .id;

    ctx.socket.send_action(Action::CloseWindow {
        id: Some(focused_id),
    })?;

    if ctx.state.windows.iter().any(|w| w.id == focused_id) {
        wait_until_closed(&mut ctx.socket, focused_id)?;
    }

    // Untracks the window only if it is really gone: an application can keep it
    // open, for example to ask about unsaved changes.
    reorder(ctx)
}

fn wait_until_closed<C: NiriClient>(socket: &mut C, window_id: u64) -> Result<()> {
    for _ in 0..CLOSE_POLL_ATTEMPTS {
        if !socket.get_windows()?.iter().any(|w| w.id == window_id) {
            break;
        }
        sleep(CLOSE_POLL_INTERVAL);
    }
    Ok(())
}

#[cfg(test)]
mod tests_close {
    use super::*;
    use crate::state::{AppState, WindowState};
    use crate::test_utils::{MockNiri, mock_config, mock_window};
    use niri_ipc::Action;
    use tempfile::tempdir;

    #[test]
    fn test_close_sidebar_window() {
        let temp_dir = tempdir().unwrap();
        let win = mock_window(10, true, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![win]);

        let mut state = AppState::default();
        let w1 = WindowState {
            id: 10,
            width: 100,
            height: 100,
            is_floating: false,
            position: None,
        };
        state.windows.push(w1);

        let mut ctx = Ctx {
            state,
            config: mock_config(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        close(&mut ctx).expect("Close failed");

        assert!(
            ctx.state.windows.is_empty(),
            "Window was not removed from state"
        );

        assert!(
            ctx.socket
                .sent_actions
                .iter()
                .any(|a| matches!(a, Action::CloseWindow { id: Some(10) }))
        );
    }

    #[test]
    fn test_close_untracked_window() {
        let temp_dir = tempdir().unwrap();
        // Focused window (ID 99) is NOT in the sidebar
        let w1 = mock_window(99, true, false, 1, None);
        let w2 = mock_window(10, false, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w1, w2]);

        let mut state = AppState::default();
        let w1 = WindowState {
            id: 10,
            width: 100,
            height: 100,
            is_floating: false,
            position: None,
        };
        state.windows.push(w1);

        let mut ctx = Ctx {
            state,
            config: Default::default(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        close(&mut ctx).expect("Close failed");

        assert_eq!(ctx.state.windows.len(), 1);
        assert_eq!(ctx.state.windows[0].id, 10);

        // CloseWindow action still sent
        assert!(
            ctx.socket
                .sent_actions
                .iter()
                .any(|a| matches!(a, Action::CloseWindow { id: Some(99) }))
        );
    }

    #[test]
    fn test_close_keeps_tracking_window_that_stays_open() {
        let temp_dir = tempdir().unwrap();
        let mut socket = MockNiri::new(vec![mock_window(10, true, true, 1, Some((1.0, 2.0)))]);
        socket.refuses_close = true;

        let mut ctx = Ctx {
            state: AppState {
                windows: vec![WindowState {
                    id: 10,
                    width: 100,
                    height: 100,
                    is_floating: false,
                    position: None,
                }],
                ..Default::default()
            },
            config: mock_config(),
            socket,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        close(&mut ctx).unwrap();

        assert_eq!(ctx.state.windows.len(), 1);
    }
}
