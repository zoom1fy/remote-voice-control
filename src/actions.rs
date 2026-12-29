//! Выполнение команд на Windows: эмуляция нажатий клавиш (SendInput).

use std::io;
use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;

use anyhow::Result;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
    INPUT, INPUT_0, INPUT_KEYBOARD, VIRTUAL_KEY, VK_F, VK_LEFT, VK_MEDIA_NEXT_TRACK,
    VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_RIGHT, VK_SHIFT, VK_VOLUME_DOWN, VK_VOLUME_MUTE,
    VK_VOLUME_UP,
};

use crate::commands::Command;

// --- Настройки ----------------------------------------------------------------

/// Сколько раз нажать громкость за одну команду.
/// Стандартный шаг Windows — 2 %, поэтому 5 нажатий ≈ +10 % (или −10 %).
const VOLUME_PRESSES: usize = 5;

/// Сколько раз нажать стрелку (вправо или влево) для перемотки.
/// YouTube: одно нажатие = 5 с, поэтому 2 нажатия = 10 с.
const SEEK_PRESSES: usize = 2;

/// Удерживать ли Shift во время перемотки.
/// Для VLC: Shift+Right / Shift+Left — шаг 10 с; поставить `true` и `SEEK_PRESSES = 1`.
const SEEK_WITH_SHIFT: bool = false;

/// Пауза между нажатием и отпусканием клавиши, мс (короче — команда выполняется быстрее).
const PRESS_HOLD_MS: u64 = 8;

/// Пауза между повторами нажатий, мс.
const REPEAT_PAUSE_MS: u64 = 12;

// --- Ввод ---------------------------------------------------------------------

/// Отправляет одно событие клавиатуры: нажатие (`keyup == false`) или отпускание.
fn send(vk: VIRTUAL_KEY, keyup: bool) -> Result<()> {
    // Скан-код берём из текущей раскладки; если система его не знает, будет 0.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;

    // Нулевые флаги — нажатие, KEYEVENTF_KEYUP — отпускание.
    let flags = if keyup {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };

    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    if sent == 0 {
        anyhow::bail!(
            "SendInput не отправил нажатие: {}",
            io::Error::last_os_error()
        );
    }
    Ok(())
}

/// Одно нажатие клавиши: keydown → короткая пауза → keyup.
fn tap(vk: VIRTUAL_KEY) -> Result<()> {
    send(vk, false)?;
    sleep(Duration::from_millis(PRESS_HOLD_MS));
    send(vk, true)
}

/// `n` нажатий подряд с небольшой паузой между повторами.
fn tap_n(vk: VIRTUAL_KEY, n: usize) -> Result<()> {
    for i in 0..n {
        tap(vk)?;
        if i + 1 < n {
            sleep(Duration::from_millis(REPEAT_PAUSE_MS));
        }
    }
    Ok(())
}

/// Перемотка стрелкой `vk` в активное (foreground) окно; с Shift, если включён SEEK_WITH_SHIFT.
fn seek(vk: VIRTUAL_KEY) -> Result<()> {
    if SEEK_WITH_SHIFT {
        send(VK_SHIFT, false)?;
        sleep(Duration::from_millis(PRESS_HOLD_MS));
    }
    let result = tap_n(vk, SEEK_PRESSES);
    if SEEK_WITH_SHIFT {
        // Shift отпускаем даже при ошибке, чтобы не оставить его зажатым.
        let _ = send(VK_SHIFT, true);
    }
    result
}

// --- Команды ------------------------------------------------------------------

/// Выполняет команду: шлёт медиа-клавиши / стрелки / F в активное окно.
pub fn perform(cmd: Command) -> Result<()> {
    match cmd {
        Command::TogglePause => tap(VK_MEDIA_PLAY_PAUSE),
        Command::VolumeUp => tap_n(VK_VOLUME_UP, VOLUME_PRESSES),
        Command::VolumeDown => tap_n(VK_VOLUME_DOWN, VOLUME_PRESSES),
        Command::SeekForward => seek(VK_RIGHT),
        Command::SeekBackward => seek(VK_LEFT),
        Command::NextTrack => tap(VK_MEDIA_NEXT_TRACK),
        Command::PreviousTrack => tap(VK_MEDIA_PREV_TRACK),
        Command::ToggleMute => tap(VK_VOLUME_MUTE),
        // F переключает полный экран в YouTube и VLC (в других плеерах может отличаться).
        Command::ToggleFullscreen => tap(VK_F),
    }
}
