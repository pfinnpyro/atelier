use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::path::PathBuf;

use super::{Viewer, ZoomMode, recovery, tabs::ClosedTab};

const HEADER: &[u8; 5] = b"ATWS2";
const OLD_HEADER: &[u8; 5] = b"ATWS1";
const MAX_WINDOWS: usize = 24;
const MAX_TABS: usize = 256;
const MAX_PATH: usize = 16 * 1024;
pub(super) const MAX_GROUP: usize = 128;
const MAX_FILE: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Restore {
    tabs: VecDeque<ClosedTab>,
    front: Option<PathBuf>,
}

fn workspace_path() -> Option<PathBuf> {
    Some(crate::settings::Settings::path()?.with_file_name("workspace.bin"))
}

fn snapshot(viewer: &Viewer, all: bool) -> Restore {
    let front = viewer.open.as_ref().and_then(|open| open.path.clone());
    let tabs = viewer
        .tabs
        .iter()
        .filter_map(|tab| {
            let (open, page, mode) = match tab {
                Some(tab) => (&tab.open, tab.current_page, tab.zoom_mode),
                None => (
                    viewer.open.as_ref()?,
                    viewer.current_page(),
                    viewer.zoom_mode,
                ),
            };
            if !all && !open.tab_pinned {
                return None;
            }
            Some(ClosedTab {
                path: open.path.clone()?,
                page,
                mode,
                zoom: open.layout.zoom(),
                pinned: open.tab_pinned,
                group: open.tab_group.clone(),
            })
        })
        .take(MAX_TABS)
        .collect();
    Restore { tabs, front }
}

fn encode(windows: &[Restore]) -> Option<Vec<u8>> {
    let mut result = HEADER.to_vec();
    result.extend((windows.len() as u16).to_le_bytes());
    for window in windows {
        result.extend((window.tabs.len() as u16).to_le_bytes());
        let front = window
            .tabs
            .iter()
            .position(|tab| Some(&tab.path) == window.front.as_ref())
            .unwrap_or(0);
        result.extend((front as u16).to_le_bytes());
        for tab in &window.tabs {
            let path = recovery::encode_path(&tab.path);
            if path.len() > MAX_PATH {
                return None;
            }
            result.extend((path.len() as u16).to_le_bytes());
            result.extend(path);
            result.extend((tab.page as u32).to_le_bytes());
            result.push(match tab.mode {
                ZoomMode::FitPage => 0,
                ZoomMode::FitWidth => 1,
                ZoomMode::Custom => 2,
            });
            result.extend(tab.zoom.to_le_bytes());
            result.push(u8::from(tab.pinned));
            let group = tab.group.as_deref().unwrap_or_default().as_bytes();
            if group.len() > MAX_GROUP {
                return None;
            }
            result.push(group.len() as u8);
            result.extend(group);
        }
    }
    (result.len() <= MAX_FILE).then_some(result)
}

fn decode(bytes: &[u8]) -> Option<Vec<Restore>> {
    fn field<const N: usize>(source: &mut Cursor<&[u8]>) -> Option<[u8; N]> {
        let mut value = [0; N];
        source.read_exact(&mut value).ok()?;
        Some(value)
    }
    let modern = bytes.starts_with(HEADER);
    let mut source = Cursor::new(bytes.strip_prefix(if modern { HEADER } else { OLD_HEADER })?);
    let windows = u16::from_le_bytes(field(&mut source)?) as usize;
    if windows > MAX_WINDOWS {
        return None;
    }
    let mut result = Vec::with_capacity(windows);
    for _ in 0..windows {
        let count = u16::from_le_bytes(field(&mut source)?) as usize;
        let front = u16::from_le_bytes(field(&mut source)?) as usize;
        if count > MAX_TABS {
            return None;
        }
        let mut tabs = VecDeque::with_capacity(count);
        for _ in 0..count {
            let length = u16::from_le_bytes(field(&mut source)?) as usize;
            if length == 0 || length > MAX_PATH {
                return None;
            }
            let mut path = vec![0; length];
            source.read_exact(&mut path).ok()?;
            let path = recovery::decode_path(path).ok()?;
            let page = u32::from_le_bytes(field(&mut source)?) as usize;
            let mode = match field(&mut source)? {
                [0] => ZoomMode::FitPage,
                [1] => ZoomMode::FitWidth,
                [2] => ZoomMode::Custom,
                _ => return None,
            };
            let zoom = f64::from_le_bytes(field(&mut source)?);
            if !zoom.is_finite() {
                return None;
            }
            let (pinned, group) = if modern {
                let pinned = match field(&mut source)? {
                    [0] => false,
                    [1] => true,
                    _ => return None,
                };
                let [length] = field(&mut source)?;
                if usize::from(length) > MAX_GROUP {
                    return None;
                }
                let mut group = vec![0; usize::from(length)];
                source.read_exact(&mut group).ok()?;
                (
                    pinned,
                    (!group.is_empty()).then_some(String::from_utf8(group).ok()?),
                )
            } else {
                (false, None)
            };
            tabs.push_back(ClosedTab {
                path,
                page,
                mode,
                zoom: zoom.clamp(0.1, 8.0),
                pinned,
                group,
            });
        }
        let front = tabs.get(front).map(|tab| tab.path.clone());
        result.push(Restore { tabs, front });
    }
    (source.position() as usize == bytes.len() - HEADER.len()).then_some(result)
}

impl Viewer {
    pub(super) fn restore_workspace(&mut self, all: bool) {
        let Some(path) = workspace_path() else {
            return;
        };
        let Ok(file) = std::fs::File::open(path) else {
            return;
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX_FILE
        {
            return;
        }
        let Some(mut windows) = decode(&bytes) else {
            return;
        };
        if !all {
            for window in &mut windows {
                window.tabs.retain(|tab| tab.pinned);
            }
        }
        let mut windows = windows.into_iter();
        self.workspace_last = bytes;
        if let Some(first) = windows.next() {
            self.workspace_restore = first;
        }
        for restore in windows.filter(|window| !window.tabs.is_empty()) {
            let mut window = self.child(None, None);
            window.viewer.workspace_restore = restore;
            self.windows.push(window);
        }
        self.ctx.request_repaint();
    }

    pub(super) fn restore_workspace_tick(&mut self) {
        if self.loading > 0 || self.locked.is_some() || !self.locked_next.is_empty() {
            return;
        }
        if let Some(tab) = self.workspace_restore.tabs.pop_front() {
            let path = tab.path.clone();
            if let Some(index) = self.tab_with(&path) {
                self.switch_to(index);
                self.restore_closed_tab(tab);
            } else {
                self.reopening.insert(path.clone(), tab);
                self.open_path(&path);
            }
            self.ctx.request_repaint_of(self.viewport);
        } else if let Some(path) = self.workspace_restore.front.take()
            && let Some(index) = self.tab_with(&path)
        {
            self.switch_to(index);
        }
    }

    pub(super) fn store_workspace(&mut self) {
        let viewers =
            std::iter::once(&*self).chain(self.windows.iter().map(|window| &window.viewer));
        if viewers.clone().any(|viewer| {
            !viewer.workspace_restore.tabs.is_empty()
                || viewer.workspace_restore.front.is_some()
                || viewer.loading > 0
                || viewer.locked.is_some()
        }) {
            return;
        }
        // Save only on a changed document set or reading position.
        let all = self.settings.restore_workspace;
        let windows: Vec<_> = viewers
            .take(MAX_WINDOWS)
            .map(|viewer| snapshot(viewer, all))
            .collect();
        let Some(bytes) = encode(&windows) else {
            return;
        };
        if self.workspace_last == bytes {
            return;
        }
        let Some(path) = workspace_path() else {
            return;
        };
        if super::write_replacing(&path, &bytes).is_ok() {
            self.workspace_last = bytes;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_workspace_files_from_before_pins_and_groups() {
        let source = Restore {
            tabs: [ClosedTab {
                path: "Existing.pdf".into(),
                page: 4,
                mode: ZoomMode::FitWidth,
                zoom: 1.5,
                pinned: false,
                group: None,
            }]
            .into(),
            front: None,
        };
        let mut bytes = encode(&[source]).unwrap();
        bytes[..OLD_HEADER.len()].copy_from_slice(OLD_HEADER);
        bytes.truncate(bytes.len() - 2);
        let restored = decode(&bytes).unwrap();
        let tab = &restored[0].tabs[0];
        assert_eq!(tab.path, PathBuf::from("Existing.pdf"));
        assert_eq!(tab.page, 4);
        assert!(!tab.pinned && tab.group.is_none());
    }

    #[test]
    fn workspace_preserves_tab_order_window_groups_and_unicode_paths() {
        let tab = |name: &str, page| ClosedTab {
            path: PathBuf::from(name),
            page,
            mode: ZoomMode::Custom,
            zoom: 1.25,
            pinned: page == 9,
            group: (page == 9).then(|| "Research".into()),
        };
        let groups = [
            Restore {
                tabs: [tab("First.pdf", 2), tab("Résumé.pdf", 9)].into(),
                front: Some("Résumé.pdf".into()),
            },
            Restore {
                tabs: [tab("Separate.pdf", 7)].into(),
                front: None,
            },
        ];
        let bytes = encode(&groups).unwrap();
        assert!(decode(&bytes[..bytes.len() - 1]).is_none());
        let restored = decode(&bytes).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].front, Some("Résumé.pdf".into()));
        assert_eq!(restored[0].tabs[0].page, 2);
        assert_eq!(restored[0].tabs[1].zoom, 1.25);
        assert!(restored[0].tabs[1].pinned);
        assert_eq!(restored[0].tabs[1].group.as_deref(), Some("Research"));
        assert_eq!(restored[1].tabs[0].path, PathBuf::from("Separate.pdf"));
    }
}
