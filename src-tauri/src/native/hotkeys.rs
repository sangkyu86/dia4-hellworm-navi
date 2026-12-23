use super::*;

// IDs 1..11, 12..22 and 23..33 are plain, Ctrl and Shift function keys.
// Registration belongs to the chord, so exchanging actions never releases it.
pub const DEFAULT: [u8; 2] = [8, 9];
pub const LAST: u8 = 33;

pub fn valid(pair: [u8; 2]) -> bool {
    pair[0] != pair[1] && pair.iter().all(|k| (1..=LAST).contains(k))
}

pub fn label(key: u8) -> String {
    format!(
        "{}F{}",
        ["", "Ctrl+", "Shift+"][((key - 1) / 11) as usize],
        (key - 1) % 11 + 1
    )
}

pub fn register(hwnd: HWND, key: u8) -> bool {
    let modifier = [0, MOD_CONTROL, MOD_SHIFT][((key - 1) / 11) as usize];
    unsafe {
        RegisterHotKey(
            hwnd,
            key.into(),
            MOD_NOREPEAT | modifier,
            VK_F1 as u32 + ((key - 1) % 11) as u32,
        ) != 0
    }
}

pub fn local(msg: &MSG, key: u8) -> bool {
    if msg.wParam != VK_F1 as usize + ((key - 1) % 11) as usize || msg.lParam & (1 << 30) != 0 {
        return false;
    }
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) < 0 };
    !down(VK_MENU)
        && !down(VK_LWIN)
        && !down(VK_RWIN)
        && down(VK_CONTROL) == ((key - 1) / 11 == 1)
        && down(VK_SHIFT) == ((key - 1) / 11 == 2)
}

pub fn choose(hwnd: HWND, pair: [u8; 2], slot: usize) -> Option<[u8; 2]> {
    if slot == 2 {
        return Some(DEFAULT);
    }
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for key in 1..=LAST {
            let mut text = label(key);
            if pair[1 - slot] == key {
                text.push_str(" (맞교환)");
            }
            let mut flags = MF_STRING;
            if key == 12 || key == 23 {
                flags |= MF_MENUBARBREAK;
            }
            if pair[slot] == key {
                flags |= MF_CHECKED;
            }
            AppendMenuW(menu, flags, key as usize, wide(&text).as_ptr());
        }
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        let key = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_WORKAREA,
            point.x,
            point.y,
            hwnd,
            null(),
        ) as u8;
        DestroyMenu(menu);
        if !(1..=LAST).contains(&key) {
            return None;
        }
        let mut next = pair;
        if pair[1 - slot] == key {
            next.swap(0, 1);
        } else {
            next[slot] = key;
        }
        Some(next)
    }
}

// Reserve new keys before writing settings. On failure only release reservations.
fn replace(
    old: [u8; 2],
    live: [bool; 2],
    next: [u8; 2],
    mut bind: impl FnMut(u8) -> bool,
    mut release: impl FnMut(u8),
    save: impl FnOnce() -> bool,
) -> Result<[bool; 2], u8> {
    let mut added = Vec::new();
    let mut registered = [true, true];
    for (slot, key) in next.into_iter().enumerate() {
        if (0..2).any(|i| old[i] == key && live[i]) {
            continue;
        }
        if !bind(key) {
            // An unrelated startup conflict must not prevent changing the other action.
            if key == old[slot] && next != old {
                registered[slot] = false;
                continue;
            }
            added.into_iter().for_each(release);
            return Err(key);
        }
        added.push(key);
    }
    if !save() {
        added.into_iter().for_each(release);
        return Err(0);
    }
    for i in 0..2 {
        if live[i] && !next.contains(&old[i]) {
            release(old[i]);
        }
    }
    Ok(registered)
}

impl Interface {
    pub(super) fn edit_keys(&mut self, slot: usize) {
        let hwnd = self.panel.hwnd;
        let old = self.opts.hotkeys;
        let Some(next) = choose(hwnd, old, slot) else {
            return;
        };
        let result = replace(
            old,
            self.health.keys,
            next,
            |k| register(hwnd, k),
            |k| unsafe {
                UnregisterHotKey(hwnd, k.into());
            },
            || {
                self.opts.hotkeys = next;
                self.opts.save().is_ok()
            },
        );
        if let Err(k) = result {
            self.opts.hotkeys = old;
            let text = if k == 0 {
                "설정을 저장할 수 없어 기존 단축키를 유지합니다.".into()
            } else {
                format!("{} 단축키를 등록할 수 없습니다. 다른 프로그램에서 사용 중인지 확인해 주세요.\n기존 단축키를 유지합니다.",label(k))
            };
            unsafe {
                MessageBoxW(
                    hwnd,
                    wide(&text).as_ptr(),
                    wide("단축키 변경").as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
        } else if let Ok(registered) = result {
            self.health.keys = registered;
            self.settings_warning = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_settings_and_key_names() {
        let opts: Options = serde_json::from_str(r#"{"sanctuary":true}"#).unwrap();
        assert_eq!(opts.hotkeys, DEFAULT);
        assert!(!valid([1, 1]) && !valid([0, 8]) && !valid([9, 34]));
        assert_eq!([8, 22, 23].map(label), ["F8", "Ctrl+F11", "Shift+F1"]);
    }
    #[test]
    fn repair_conflicts_one_at_a_time() {
        let result = replace(
            DEFAULT,
            [false, false],
            [12, 9],
            |k| k == 12,
            |_| panic!(),
            || true,
        );
        assert_eq!(result, Ok([true, false]));
    }
    #[test]
    fn swap_and_rollback() {
        let mut released = vec![];
        let mut change = |keys, fail, save| {
            replace(
                DEFAULT,
                [true, true],
                keys,
                |k| k != fail,
                |k| released.push(k),
                || save,
            )
        };
        assert_eq!(change([9, 8], 0, true), Ok([true, true]));
        assert_eq!(change([1, 2], 2, true), Err(2));
        assert_eq!(change([8, 3], 0, false), Err(0));
        assert_eq!(change([8, 4], 0, true), Ok([true, true]));
        assert_eq!(released, [1, 3, 9]);
    }
}
