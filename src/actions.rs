//! Выполнение команд на Windows: эмуляция нажатий клавиш (SendInput).

use std::io;
use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;

use anyhow::Result;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
    INPUT, INPUT_0, INPUT_KEYBOARD, VIRTUAL_KEY, VK_0, VK_CONTROL, VK_D, VK_F, VK_F5, VK_L,
    VK_LEFT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    VK_MEDIA_STOP, VK_OEM_COMMA, VK_OEM_PERIOD, VK_RIGHT, VK_SHIFT, VK_TAB, VK_VOLUME_DOWN,
    VK_VOLUME_MUTE, VK_VOLUME_UP,
};

use crate::commands::Command;

// --- Настройки ----------------------------------------------------------------

/// Шаг громкости за одну команду (в долях от максимума): ±10 %.
const VOLUME_STEP: f32 = 0.10;

/// Запасной вариант громкости — медиа-клавишами, если Core Audio недоступен:
/// стандартный шаг Windows 2 %, поэтому 5 нажатий ≈ 10 %.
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

/// Нажатие клавиши `vk` с зажатыми модификаторами: Shift+., Ctrl+Tab, Win+D…
/// Модификаторы отпускаются в обратном порядке, даже если нажатие не удалось.
fn chord(mods: &[VIRTUAL_KEY], vk: VIRTUAL_KEY) -> Result<()> {
    let mut pressed = 0;
    let mut result = Ok(());
    for &m in mods {
        match send(m, false) {
            Ok(()) => pressed += 1,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    if result.is_ok() {
        sleep(Duration::from_millis(PRESS_HOLD_MS));
        result = tap(vk);
        sleep(Duration::from_millis(PRESS_HOLD_MS));
    }
    for &m in mods[..pressed].iter().rev() {
        // Модификатор отпускаем в любом случае, чтобы не оставить его зажатым.
        let _ = send(m, true);
    }
    result
}

// --- Громкость ----------------------------------------------------------------

/// Открывает громкость устройства вывода по умолчанию и вызывает `f`.
/// Err — если COM или аудиоустройство недоступны.
fn with_endpoint_volume(
    f: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<()>,
) -> Result<()> {
    // Инициализируем COM на текущем потоке (повторный вызов безвреден).
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        f(&volume)?;
    }
    Ok(())
}

/// Меняет громкость устройства вывода по умолчанию на `delta` (0.10 = +10 %) через
/// Core Audio: один вызов SetMasterVolumeLevelScalar (~1 мс) вместо пяти нажатий
/// медиа-клавиш (~100 мс).
fn volume_step(delta: f32) -> Result<()> {
    with_endpoint_volume(|v| unsafe {
        let current = v.GetMasterVolumeLevelScalar()?;
        let next = (current + delta).clamp(0.0, 1.0);
        v.SetMasterVolumeLevelScalar(next, std::ptr::null())
    })
}

/// Устанавливает громкость устройства вывода по умолчанию: `level` в долях (0.0–1.0).
fn volume_set(level: f32) -> Result<()> {
    with_endpoint_volume(|v| unsafe {
        v.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
    })
}

// --- Команды ------------------------------------------------------------------

/// Выполняет команду: шлёт медиа-клавиши, стрелки, буквы и сочетания в активное окно.
pub fn perform(cmd: Command) -> Result<()> {
    match cmd {
        Command::TogglePause => tap(VK_MEDIA_PLAY_PAUSE),
        // Стоп — отдельная медиа-клавиша (в отличие от паузы).
        Command::StopPlayback => tap(VK_MEDIA_STOP),
        // Громкость — сразу через Core Audio; если он недоступен, запасной путь медиа-клавишами.
        Command::VolumeUp => {
            volume_step(VOLUME_STEP).or_else(|_| tap_n(VK_VOLUME_UP, VOLUME_PRESSES))
        }
        Command::VolumeDown => {
            volume_step(-VOLUME_STEP).or_else(|_| tap_n(VK_VOLUME_DOWN, VOLUME_PRESSES))
        }
        // Абсолютная громкость 0–100 % — только через Core Audio.
        Command::SetVolume(pct) => volume_set(f32::from(pct) / 100.0),
        Command::SeekForward => seek(VK_RIGHT),
        Command::SeekBackward => seek(VK_LEFT),
        // «В начало» — клавиша 0 (YouTube: переход к началу ролика).
        Command::SeekStart => tap(VK_0),
        Command::NextTrack => tap(VK_MEDIA_NEXT_TRACK),
        Command::PreviousTrack => tap(VK_MEDIA_PREV_TRACK),
        Command::ToggleMute => tap(VK_VOLUME_MUTE),
        // F переключает полный экран в YouTube и VLC (в других плеерах может отличаться).
        Command::ToggleFullscreen => tap(VK_F),
        // Скорость в YouTube: Shift+. быстрее, Shift+, медленнее (шаг 0.25×).
        Command::SpeedUp => chord(&[VK_SHIFT], VK_OEM_PERIOD),
        Command::SpeedDown => chord(&[VK_SHIFT], VK_OEM_COMMA),
        // Вкладки в браузерах: Ctrl+Tab — следующая, Ctrl+Shift+Tab — предыдущая.
        Command::TabNext => chord(&[VK_CONTROL], VK_TAB),
        Command::TabPrev => chord(&[VK_CONTROL, VK_SHIFT], VK_TAB),
        // Win+D сворачивает все окна, повторное нажатие возвращает их обратно.
        Command::ShowDesktop => chord(&[VK_LWIN], VK_D),
        Command::RefreshPage => tap(VK_F5),
        Command::LockPc => chord(&[VK_LWIN], VK_L),
    }
}
