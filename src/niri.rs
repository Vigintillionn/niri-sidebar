use anyhow::{Context, Result, bail};
use niri_ipc::{Action, PositionChange};
use niri_ipc::{Request, Response, socket::Socket};
pub use niri_ipc::{Window, Workspace};

pub trait NiriClient {
    fn get_windows(&mut self) -> Result<Vec<Window>>;
    fn get_active_window(&mut self) -> Result<Window>;
    fn get_active_workspace(&mut self) -> Result<Workspace>;
    fn get_screen_dimensions(&mut self) -> Result<(i32, i32)>;
    fn send_action(&mut self, action: Action) -> Result<Response>;
    /// Moves a floating window to a position measured from the output's top left corner.
    fn move_window_to(&mut self, window: &Window, x: f64, y: f64) -> Result<Response>;
}

// `SetFixed` is relative to the area left over by bars, which niri does not expose.
// Reported window positions are relative to the output, so move by the difference.
fn position_change(current: f64, target: f64) -> PositionChange {
    PositionChange::AdjustFixed(target - current)
}

pub fn connect() -> Result<Socket> {
    Socket::connect().context("Failed to connect to Niri socket")
}

impl NiriClient for Socket {
    fn get_windows(&mut self) -> Result<Vec<Window>> {
        match self.send(Request::Windows)? {
            Ok(Response::Windows(windows)) => Ok(windows),
            _ => bail!("Unexpected response from Niri when fetching windows"),
        }
    }

    fn get_active_window(&mut self) -> Result<Window> {
        match self.send(Request::FocusedWindow)? {
            Ok(Response::FocusedWindow(Some(window))) => Ok(window),
            Ok(Response::FocusedWindow(None)) => bail!("No window focused"),
            _ => bail!("Unexpected response from Niri when fetching windows"),
        }
    }

    fn get_active_workspace(&mut self) -> Result<Workspace> {
        match self.send(Request::Workspaces)? {
            Ok(Response::Workspaces(workspaces)) => workspaces
                .into_iter()
                .find(|w| w.is_focused)
                .context("No active workspace found"),
            _ => bail!("Unexpected response from Niri when fetching workspaces"),
        }
    }

    fn get_screen_dimensions(&mut self) -> Result<(i32, i32)> {
        let workspace = self.get_active_workspace()?;
        let target_output_name = workspace
            .output
            .context("Focused workspace is not on an output")?;

        match self.send(Request::Outputs)? {
            Ok(Response::Outputs(outputs)) => {
                let output = outputs
                    .values()
                    .find(|o| o.name == target_output_name)
                    .context("Output not found")?;

                // Return the logical size
                let logical = output
                    .logical
                    .as_ref()
                    .context("Output has no logical size")?;
                Ok((
                    logical.width.try_into().unwrap_or(1920),
                    logical.height.try_into().unwrap_or(1080),
                ))
            }
            _ => bail!("Unexpected response from Niri when fetching outputs"),
        }
    }

    fn send_action(&mut self, action: Action) -> Result<Response> {
        self.send(Request::Action(action))?
            .map_err(|e| anyhow::anyhow!(e))
    }

    fn move_window_to(&mut self, window: &Window, x: f64, y: f64) -> Result<Response> {
        let (current_x, current_y) = window
            .layout
            .tile_pos_in_workspace_view
            .context("Window has no position")?;

        self.send_action(Action::MoveFloatingWindow {
            id: Some(window.id),
            x: position_change(current_x, x),
            y: position_change(current_y, y),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_position_change_is_relative_to_current_position() {
        assert_eq!(
            position_change(40.0, 100.0),
            PositionChange::AdjustFixed(60.0)
        );
        assert_eq!(
            position_change(100.0, -390.0),
            PositionChange::AdjustFixed(-490.0)
        );
    }
}
