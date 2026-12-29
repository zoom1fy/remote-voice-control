//! Мягкие звуковые отклики: короткий сигнал при активации «Рэм» и при выполненной
//! команде. Тоны синтезируются в памяти (WAV, PCM16) и играют асинхронно через winmm
//! PlaySoundW — без файлов на диске и без задержки для основного потока.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

/// Частота дискретизации синтеза, Гц.
const RATE: u32 = 22_050;
/// Пиковая амплитуда нот (0..1): тихо и мягко, чтобы не перебивать звук из колонок.
const AMP: f32 = 0.20;

/// Одна нота: частота (Гц) и длительность (мс).
struct Note {
    hz: f32,
    ms: u32,
}

/// «Рэм» услышан: два мягких восходящих тона (E5 → B5).
const WAKE: &[Note] = &[Note { hz: 659.26, ms: 70 }, Note { hz: 987.77, ms: 110 }];
/// Команда выполнена: один короткий мягкий тон (B5).
const DONE: &[Note] = &[Note { hz: 987.77, ms: 90 }];

/// Сыграть сигнал активации (когда окно после «Рэм» открылось заново).
pub fn wake() {
    play(wake_wav());
}

/// Сыграть сигнал выполненной команды.
pub fn done() {
    play(done_wav());
}

fn wake_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| synth(WAKE))
}

fn done_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| synth(DONE))
}

/// Асинхронно проигрывает WAV из памяти. Буфер живёт в `static`, пока играет звук,
/// как того требует PlaySoundW с SND_MEMORY | SND_ASYNC. Звук не критичен для работы,
/// поэтому ошибку PlaySoundW молча игнорируем (как и отсутствие аудиоустройства).
fn play(wav: &'static [u8]) {
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_ASYNC | SND_MEMORY | SND_NODEFAULT,
        );
    }
}

/// Синтезирует WAV (PCM16, моно, 22.05 кГц) из последовательности нот.
fn synth(notes: &[Note]) -> Vec<u8> {
    let samples = render(notes);
    let data_len = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // размер fmt-блока
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // моно
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes()); // байт в секунду
    wav.extend_from_slice(&2u16.to_le_bytes()); // выравнивание блока
    wav.extend_from_slice(&16u16.to_le_bytes()); // бит на сэмпл
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav
}

/// Сумма нот: синус с тихой второй гармоникой, плавной атакой (8 мс) и плавным
/// затуханием в конце (30 мс), чтобы не было щелчков.
fn render(notes: &[Note]) -> Vec<f32> {
    let mut out = Vec::new();
    for note in notes {
        let n = (RATE * note.ms / 1000) as usize;
        let attack = ((RATE * 8 / 1000) as usize).min(n / 2).max(1);
        let release = ((RATE * 30 / 1000) as usize).min(n / 2).max(1);
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            // Мягкий тембр: основной тон + тихая вторая гармоника (запас 1.15 на неё).
            let wave = (TAU * note.hz * t).sin() + 0.15 * (TAU * 2.0 * note.hz * t).sin();
            let a = if i < attack {
                0.5 - 0.5 * (PI * i as f32 / attack as f32).cos()
            } else {
                1.0
            };
            let left = n - i;
            let r = if left < release {
                0.5 - 0.5 * (PI * left as f32 / release as f32).cos()
            } else {
                1.0
            };
            out.push(wave * a * r * AMP / 1.15);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid_pcm16_mono() {
        for notes in [WAKE, DONE] {
            let wav = synth(notes);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(
                u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
                wav.len() - 8,
                "размер RIFF"
            );
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1, "PCM");
            assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1, "моно");
            assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), RATE);
            assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16, "16 бит");
            assert_eq!(&wav[36..40], b"data");
            assert_eq!(
                u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
                wav.len() - 44,
                "размер data"
            );
            // Длительность = сумме длительностей нот (каждая нота округляется вниз до сэмпла).
            let expected_samples: usize = notes
                .iter()
                .map(|n| (RATE * n.ms / 1000) as usize)
                .sum();
            assert_eq!((wav.len() - 44) / 2, expected_samples);
        }
    }

    #[test]
    fn sound_is_soft_without_clicks() {
        for notes in [WAKE, DONE] {
            let samples = render(notes);
            let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.1 && peak < 0.25, "пик должен быть тихим: {peak}");
            // Плавный вход и выход: первый и последний сэмплы около нуля.
            assert!(samples[0].abs() < 0.005, "вход: {}", samples[0]);
            assert!(samples.last().unwrap().abs() < 0.005, "выход");
            // Нет щелчков: шаг между соседними сэмплами небольшой.
            let max_step = samples
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0f32, f32::max);
            assert!(max_step < 0.12, "max_step={max_step}");
        }
    }
}
