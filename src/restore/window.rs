//! Where the restored window goes (SPEC 14): on its saved monitor at its
//! saved position when that monitor is still there and the position falls
//! inside it; otherwise its saved size (capped to the primary monitor)
//! centered on the primary monitor. Pure, so it is tested without a
//! display.

use super::model::WindowSnapshot;

/// A monitor as winit describes it, in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub name: Option<String>,
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub scale_factor: f64,
}

impl MonitorInfo {
    fn contains(&self, (x, y): (i32, i32)) -> bool {
        let (left, top) = self.position;
        x >= left
            && y >= top
            && i64::from(x) < i64::from(left) + i64::from(self.size.0)
            && i64::from(y) < i64::from(top) + i64::from(self.size.1)
    }
}

/// Outer position and inner size to create the window with, in physical
/// pixels; `None` leaves winit's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub position: Option<(i32, i32)>,
    pub size: Option<(u32, u32)>,
}

/// Smallest restored size, so a broken file cannot make the window vanish.
const MIN_SIZE: u32 = 200;

pub fn place(
    saved: &WindowSnapshot,
    monitors: &[MonitorInfo],
    primary: Option<usize>,
) -> Placement {
    if saved.size.0 == 0 || saved.size.1 == 0 {
        return Placement {
            position: None,
            size: None,
        };
    }
    let same = saved
        .monitor
        .as_ref()
        .and_then(|name| monitors.iter().find(|m| m.name.as_ref() == Some(name)));
    if let (Some(monitor), Some(position)) = (same, saved.position)
        && monitor.contains(position)
    {
        return Placement {
            position: Some(position),
            size: Some(scaled(saved, monitor)),
        };
    }
    let Some(primary) = primary.and_then(|i| monitors.get(i)).or(monitors.first()) else {
        return Placement {
            position: None,
            size: Some(clamp_min(saved.size)),
        };
    };
    let (w, h) = scaled(saved, primary);
    let size = (w.min(primary.size.0), h.min(primary.size.1));
    let size = clamp_min(size);
    let x = primary.position.0 + (i64::from(primary.size.0) - i64::from(size.0)).max(0) as i32 / 2;
    let y = primary.position.1 + (i64::from(primary.size.1) - i64::from(size.1)).max(0) as i32 / 2;
    Placement {
        position: Some((x, y)),
        size: Some(size),
    }
}

/// The saved size converted to `monitor`'s scale.
fn scaled(saved: &WindowSnapshot, monitor: &MonitorInfo) -> (u32, u32) {
    let ratio = if saved.scale_factor > 0.0 && monitor.scale_factor > 0.0 {
        monitor.scale_factor / saved.scale_factor
    } else {
        1.0
    };
    let conv = |v: u32| {
        (f64::from(v) * ratio)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32
    };
    clamp_min((conv(saved.size.0), conv(saved.size.1)))
}

fn clamp_min((w, h): (u32, u32)) -> (u32, u32) {
    (w.max(MIN_SIZE), h.max(MIN_SIZE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, position: (i32, i32), size: (u32, u32), scale: f64) -> MonitorInfo {
        MonitorInfo {
            name: Some(name.to_owned()),
            position,
            size,
            scale_factor: scale,
        }
    }

    fn saved(
        monitor: Option<&str>,
        position: Option<(i32, i32)>,
        size: (u32, u32),
        scale: f64,
    ) -> WindowSnapshot {
        WindowSnapshot {
            monitor: monitor.map(str::to_owned),
            position,
            size,
            scale_factor: scale,
            maximized: false,
            fullscreen: false,
        }
    }

    fn monitors() -> Vec<MonitorInfo> {
        vec![
            monitor("DISPLAY1", (0, 0), (2560, 1440), 1.5),
            monitor("DISPLAY2", (2560, 0), (1920, 1080), 1.0),
        ]
    }

    #[test]
    fn same_monitor_keeps_position_and_size() {
        let s = saved(Some("DISPLAY2"), Some((2700, 100)), (1200, 800), 1.0);
        assert_eq!(
            place(&s, &monitors(), Some(0)),
            Placement {
                position: Some((2700, 100)),
                size: Some((1200, 800)),
            }
        );
    }

    #[test]
    fn missing_monitor_centers_on_the_primary_with_its_scale() {
        // Saved on a 1.0 monitor that is gone; the primary is 1.5.
        let s = saved(Some("DISPLAY3"), Some((5000, 100)), (1200, 800), 1.0);
        assert_eq!(
            place(&s, &monitors(), Some(0)),
            Placement {
                position: Some(((2560 - 1800) / 2, (1440 - 1200) / 2)),
                size: Some((1800, 1200)),
            }
        );
    }

    #[test]
    fn position_outside_its_monitor_centers_and_caps_the_size() {
        let s = saved(Some("DISPLAY1"), Some((-3000, 0)), (4000, 3000), 1.5);
        assert_eq!(
            place(&s, &monitors(), Some(0)),
            Placement {
                position: Some((0, 0)),
                size: Some((2560, 1440)),
            }
        );
    }

    #[test]
    fn no_saved_size_or_no_monitors() {
        let s = saved(None, None, (0, 0), 1.0);
        assert_eq!(place(&s, &monitors(), Some(0)).size, None);
        let s = saved(Some("DISPLAY1"), Some((10, 10)), (50, 900), 1.0);
        assert_eq!(
            place(&s, &[], None),
            Placement {
                position: None,
                size: Some((200, 900)),
            }
        );
    }
}
