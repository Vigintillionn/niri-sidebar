use crate::commands::movefrom::move_to;
use crate::commands::reorder;
use crate::commands::togglewindow::add_to_sidebar;
use crate::config::load_config;
use crate::niri::connect;
use crate::state::{get_session_dir, load_state, save_state};
use crate::window_rules::resolve_auto_add;
use crate::{Ctx, NiriClient};
use anyhow::Result;
use fslock::LockFile;
use niri_ipc::socket::Socket;
use niri_ipc::{Event, Request, Window};

pub fn listen(mut ctx: Ctx<Socket>) -> Result<()> {
    let _ = ctx.socket.send(Request::EventStream)?;
    let mut read_event = ctx.socket.read_events();
    println!("niri-sidebar: Listening for window events...");

    loop {
        let event = match read_event() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("niri-sidebar: IPC error: {}", e);
                anyhow::bail!("Fatal IPC error: {}", e);
            }
        };

        let result = match event {
            Event::WindowClosed { id } => handle_close_event(id),
            Event::WindowFocusChanged { .. } => handle_focus_change(),
            Event::WorkspaceActivated { id, focused: true } => handle_workspace_focus(id),
            Event::WindowOpenedOrChanged { window } => handle_new_window(&window),
            _ => Ok(()),
        };

        if let Err(e) = result {
            eprintln!("niri-sidebar: Failed to handle event: {:#}", e);
        }
    }
}

fn get_ctx() -> Result<(Ctx<Socket>, LockFile)> {
    let cache_dir = get_session_dir()?;
    let mut lock_path = cache_dir.clone();
    lock_path.push("instance.lock");
    let mut lock_file = LockFile::open(&lock_path)?;
    lock_file.lock()?;

    let state = load_state(&cache_dir)?;
    let config = load_config();
    let ctx = Ctx {
        state,
        config,
        socket: connect()?,
        cache_dir,
    };

    Ok((ctx, lock_file))
}

fn handle_close_event(closed_id: u64) -> Result<()> {
    let (mut ctx, _lock) = get_ctx()?;
    process_close(&mut ctx, closed_id)
}

fn handle_focus_change() -> Result<()> {
    let (mut ctx, _lock) = get_ctx()?;
    process_focus(&mut ctx)
}

fn handle_workspace_focus(ws_id: u64) -> Result<()> {
    let (mut ctx, _lock) = get_ctx()?;
    if ctx.config.interaction.sticky {
        process_move(&mut ctx, ws_id)
    } else {
        Ok(())
    }
}

fn handle_new_window(window: &Window) -> Result<()> {
    let (mut ctx, _lock) = get_ctx()?;
    process_new_window(&mut ctx, window)
}

pub fn process_close<C: NiriClient>(ctx: &mut Ctx<C>, closed_id: u64) -> Result<()> {
    if ctx.state.ignored_windows.contains(&closed_id) {
        ctx.state.ignored_windows.retain(|id| *id != closed_id);
        save_state(&ctx.state, &ctx.cache_dir)?;
    }

    if let Some(index) = ctx.state.windows.iter().position(|w| w.id == closed_id) {
        println!("Sidebar window {} closed. Reordering...", closed_id);

        ctx.state.windows.remove(index);
        save_state(&ctx.state, &ctx.cache_dir)?;
        dbg!(&ctx.state);

        reorder(ctx)?;
    }

    Ok(())
}

pub fn process_focus<C: NiriClient>(ctx: &mut Ctx<C>) -> Result<()> {
    reorder(ctx)?;
    Ok(())
}

pub fn process_move<C: NiriClient>(ctx: &mut Ctx<C>, ws_id: u64) -> Result<()> {
    let windows: Vec<_> = ctx.socket.get_windows()?;
    let sidebar_windows = windows
        .iter()
        .filter(|w| ctx.state.windows.iter().any(|ws| ws.id == w.id))
        .collect();
    move_to(ctx, sidebar_windows, ws_id)?;
    Ok(())
}

pub fn process_new_window<C: NiriClient>(ctx: &mut Ctx<C>, window: &Window) -> Result<()> {
    // Any title or workspace change also ends up here, so a window the user removed
    // has to stay ignored until it closes or auto_add would pull it back in.
    if ctx.state.ignored_windows.contains(&window.id) {
        return Ok(());
    }

    if resolve_auto_add(&ctx.config.window_rule, window)
        && !ctx.state.windows.iter().any(|w| w.id == window.id)
    {
        add_to_sidebar(ctx, window)?;
        save_state(&ctx.state, &ctx.cache_dir)?;
        reorder(ctx)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, WindowRule};
    use crate::state::{AppState, WindowState};
    use crate::test_utils::{MockNiri, mock_window};
    use niri_ipc::{Action, WorkspaceReferenceArg};
    use regex::Regex;
    use tempfile::tempdir;

    #[test]
    fn test_process_close_removes_window_and_reorders() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let mut state = AppState::default();
        let w1 = WindowState {
            id: 100,
            width: 500,
            height: 500,
            is_floating: false,
            position: None,
        };
        let w2 = WindowState {
            id: 200,
            width: 500,
            height: 500,
            is_floating: true,
            position: Some((1.0, 2.0)),
        };
        state.windows.push(w1);
        state.windows.push(w2);

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        let w200 = mock_window(200, false, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w100, w200]);

        let mut ctx = Ctx {
            state,
            config: Config::default(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        process_close(&mut ctx, 100).expect("Process close failed");

        // 100 removed
        assert!(!ctx.state.windows.iter().any(|w| w.id == 100));
        assert_eq!(ctx.state.windows.len(), 1);
        assert_eq!(ctx.state.windows[0].id, 200);
        // Reorder should have run (sending actions)
        assert!(!ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_process_close_ignores_unknown_window() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let mut state = AppState::default();
        let w1 = WindowState {
            id: 100,
            width: 500,
            height: 500,
            is_floating: false,
            position: None,
        };
        state.windows.push(w1);

        let mock = MockNiri::new(vec![]);

        let mut ctx = Ctx {
            state,
            config: Config::default(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        process_close(&mut ctx, 999).expect("Process close failed");

        // State should still have Window 100
        assert_eq!(ctx.state.windows.len(), 1);
        assert_eq!(ctx.state.windows[0].id, 100);

        // No reorder actions should have been sent
        assert!(ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_process_move_consolidates_tracked_windows_from_all_workspaces() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let mut state = AppState::default();
        let w1 = WindowState {
            id: 10,
            width: 100,
            height: 200,
            is_floating: true,
            position: Some((1.0, 2.0)),
        };
        let w2 = WindowState {
            id: 20,
            width: 100,
            height: 200,
            is_floating: true,
            position: Some((1.0, 2.0)),
        };
        state.windows.push(w1);
        state.windows.push(w2);

        // Window 10: Tracked, on WS 1
        let w10 = mock_window(10, true, false, 1, Some((1.0, 2.0)));
        // Window 20: Tracked, on WS 2
        let w20 = mock_window(20, true, false, 2, Some((1.0, 2.0)));
        // Window 30: Untracked, on WS 1
        let w30 = mock_window(30, true, false, 1, Some((1.0, 2.0)));

        let mock = MockNiri::new(vec![w10, w20, w30]);

        let mut ctx = Ctx {
            state,
            config: Config::default(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        let target_ws = 99;

        process_move(&mut ctx, target_ws).expect("process_move failed");
        let actions = &ctx.socket.sent_actions;

        // Should have 2 actions (for ID 10 and 20)
        assert_eq!(actions.len(), 2);

        let check_action = |act: &Action, expected_id: u64| {
            if let Action::MoveWindowToWorkspace {
                window_id,
                reference,
                ..
            } = act
            {
                assert_eq!(*window_id, Some(expected_id));
                match reference {
                    WorkspaceReferenceArg::Id(id) => assert_eq!(*id, target_ws),
                    _ => panic!("Wrong target workspace"),
                }
            } else {
                panic!("Wrong action type");
            }
        };

        check_action(&actions[0], 10);
        check_action(&actions[1], 20);
    }

    #[test]
    fn test_process_new_window_adds_when_autoadd_true() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let state = AppState::default();

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w100]);

        let config = Config {
            window_rule: vec![WindowRule {
                app_id: Some(Regex::new(r"test").unwrap()),
                auto_add: true,
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut ctx = Ctx {
            state,
            config,
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        process_new_window(&mut ctx, &w100).expect("Process new window failed");

        // 100 added
        assert!(ctx.state.windows.iter().any(|w| w.id == 100));
        assert_eq!(ctx.state.windows.len(), 1);
        assert_eq!(ctx.state.windows[0].id, 100);
        // Reorder should have run (sending actions)
        assert!(!ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_process_new_window_ignores_when_autoadd_false() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let state = AppState::default();

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w100]);

        let config = Config {
            window_rule: vec![WindowRule {
                app_id: Some(Regex::new(r"test").unwrap()),
                auto_add: false,
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut ctx = Ctx {
            state,
            config,
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        process_new_window(&mut ctx, &w100).expect("Process new window failed");

        // 100 ignored
        assert!(!ctx.state.windows.iter().any(|w| w.id == 100));
        assert_eq!(ctx.state.windows.len(), 0);
        // Reorder should not have run
        assert!(ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_process_new_window_ignores_when_no_rule() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let state = AppState::default();

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w100]);

        let mut ctx = Ctx {
            state,
            config: Config::default(),
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        process_new_window(&mut ctx, &w100).expect("Process new window failed");

        // 100 ignored
        assert!(!ctx.state.windows.iter().any(|w| w.id == 100));
        assert_eq!(ctx.state.windows.len(), 0);
        // Reorder should not have run
        assert!(ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_process_new_window_ignores_after_removed_from_sidebar() {
        let temp_dir = tempdir().unwrap();
        unsafe {
            std::env::set_var("NIRI_SIDEBAR_TEST_DIR", temp_dir.path());
        }

        let mut state = AppState::default();
        state.ignored_windows.push(100);

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        let mock = MockNiri::new(vec![w100]);

        let config = Config {
            window_rule: vec![WindowRule {
                app_id: Some(Regex::new(r"test").unwrap()),
                auto_add: true,
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut ctx = Ctx {
            state,
            config,
            socket: mock,
            cache_dir: temp_dir.path().to_path_buf(),
        };

        let w100 = mock_window(100, true, true, 1, Some((1.0, 2.0)));
        process_new_window(&mut ctx, &w100).expect("Process new window failed");

        // 100 ignored
        assert!(!ctx.state.windows.iter().any(|w| w.id == 100));
        assert_eq!(ctx.state.windows.len(), 0);
        // Reorder should not have run
        assert!(ctx.socket.sent_actions.is_empty());
    }

    #[test]
    fn test_removed_window_stays_ignored_until_closed() {
        let temp_dir = tempdir().unwrap();
        let window = mock_window(100, true, true, 1, Some((1.0, 2.0)));

        let mut ctx = Ctx {
            state: AppState {
                ignored_windows: vec![100],
                ..Default::default()
            },
            config: Config {
                window_rule: vec![WindowRule {
                    auto_add: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            socket: MockNiri::new(vec![window.clone()]),
            cache_dir: temp_dir.path().to_path_buf(),
        };

        process_new_window(&mut ctx, &window).unwrap();
        process_new_window(&mut ctx, &window).unwrap();
        assert!(ctx.state.windows.is_empty());

        process_close(&mut ctx, 100).unwrap();
        assert!(ctx.state.ignored_windows.is_empty());
        let saved_state = load_state(temp_dir.path()).unwrap();
        assert!(saved_state.ignored_windows.is_empty());
    }
}
