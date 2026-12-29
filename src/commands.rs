//! Распознанный текст → команда. Чистая логика, без ввода-вывода.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// «перемотай» — +10 секунд вперёд.
    SeekForward,
    /// «назад» — −10 секунд назад.
    SeekBackward,
    /// «пауза» — play/pause.
    TogglePause,
    VolumeUp,
    VolumeDown,
    /// «выключи звук» — включить/выключить звук (mute).
    ToggleMute,
    /// «следующий» — следующий трек/видео.
    NextTrack,
    /// «предыдущий» — предыдущий трек/видео.
    PreviousTrack,
    /// «во весь экран» — переключить полноэкранный режим (клавиша F).
    ToggleFullscreen,
}

/// Слова-подсказки для распознавателя (wavo::Options::hotwords).
pub const HOTWORDS: &[&str] = &[
    "перемотай",
    "назад",
    "пауза",
    "громче",
    "тише",
    "следующий",
    "предыдущий",
    "заглуши",
    "фулскрин",
];

// Словари ключевых слов — всё в одном месте. Слова записаны в нормализованном виде
// (строчные, «ё» → «е»). Стемы — простое начало/конец слова, без морфологии.

// SeekForward: перемота(й/ть/ю), промота(й/ть/ю), вперёд, дальше, скип, скипни.
const SEEK_PREFIX: &[&str] = &["перемота", "промота"];
const SEEK_WORDS: &[&str] = &["вперед", "дальше", "скип", "скипни"];

// SeekBackward: отмота(й/ть), назад, обратно, rewind, back.
// Проверяется по всему тексту до остальных команд: «перемотай назад» — это назад.
const BACK_PREFIX: &[&str] = &["отмота"];
const BACK_WORDS: &[&str] = &["назад", "обратно", "back", "rewind"];

// TogglePause: пауз(а/у/ы), останов(и/ить/ись), продолж(и/ить/ай), возобнов(и), плей, стоп…
const PAUSE_PREFIX: &[&str] = &["пауз", "останов", "продолж", "возобнов"];
const PAUSE_WORDS: &[&str] = &["плей", "play", "pause", "resume", "стоп"];

// VolumeUp: (по)громче, прибав(ь/ить), увелич(ь/ить), louder, «громкость выше».
const UP_PREFIX: &[&str] = &["прибав", "увелич"];
const UP_ENDING: &[&str] = &["громче"];
const UP_WORDS: &[&str] = &["louder"];
const UP_PHRASES: &[(&str, &str)] = &[("громкость", "выше")];

// VolumeDown: (по)тише, убав(ь/ить), уменьш(и/ить), сбав(ь), quieter.
const DOWN_PREFIX: &[&str] = &["убав", "уменьш", "сбав"];
const DOWN_ENDING: &[&str] = &["тише"];
const DOWN_WORDS: &[&str] = &["quieter"];

// NextTrack: следующ(ий/ее/ая), некст, next.
const NEXT_PREFIX: &[&str] = &["следующ"];
const NEXT_WORDS: &[&str] = &["некст", "next"];

// PreviousTrack: предыдущ(ий/ее/ая), prev, previous.
const PREV_PREFIX: &[&str] = &["предыдущ"];
const PREV_WORDS: &[&str] = &["prev", "previous"];

// ToggleMute: заглуш(и/ить), mute/unmute, тишина; «выключи/включи звук», «без звука»…
const MUTE_PREFIX: &[&str] = &["заглуш"];
const MUTE_WORDS: &[&str] = &["mute", "unmute", "тишина"];
const MUTE_PHRASES: &[(&str, &str)] = &[
    ("выключи", "звук"),
    ("включи", "звук"),
    ("звук", "выключи"),
    ("звук", "включи"),
    ("убери", "звук"),
    ("верни", "звук"),
    ("без", "звука"),
];

// ToggleFullscreen: полноэкран(ный), фулскрин, fullscreen; «(во/на) весь экран», «полный экран».
const FULL_PREFIX: &[&str] = &["полноэкран"];
const FULL_WORDS: &[&str] = &["фулскрин", "fullscreen"];
const FULL_PHRASES: &[(&str, &str)] = &[("весь", "экран"), ("полный", "экран")];

/// Возвращает команду, если в тексте есть её ключевое слово.
/// «Назад»/«отмотай» важнее остальных: «перемотай назад» — это именно назад.
/// В остальных случаях побеждает ключевое слово, встретившееся раньше (левее).
pub fn parse(text: &str) -> Option<Command> {
    let norm = normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();

    if words
        .iter()
        .any(|&w| starts_with(BACK_PREFIX, w) || BACK_WORDS.contains(&w))
    {
        return Some(Command::SeekBackward);
    }

    for (i, &word) in words.iter().enumerate() {
        if let Some(cmd) = match_word(word, words.get(i + 1).copied()) {
            return Some(cmd);
        }
    }
    None
}

/// Строчные буквы, «ё» → «е», пунктуация (любой не-буквенный символ) → пробел.
/// Лишние пробелы схлопываются за счёт `split_whitespace` в `parse`.
fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                out.push(if lc == 'ё' { 'е' } else { lc });
            }
        } else {
            out.push(' ');
        }
    }
    out
}

/// Начинается ли слово с одного из стемов.
fn starts_with(list: &[&str], word: &str) -> bool {
    list.iter().any(|s| word.starts_with(*s))
}

/// Проверяет одно слово (и следующее за ним — для фраз вроде «выключи звук»).
fn match_word(word: &str, next: Option<&str>) -> Option<Command> {
    let ends = |list: &[&str]| list.iter().any(|s| word.ends_with(*s));
    let pair = |list: &[(&str, &str)]| list.iter().any(|(a, b)| word == *a && next == Some(*b));

    if starts_with(SEEK_PREFIX, word) || SEEK_WORDS.contains(&word) {
        Some(Command::SeekForward)
    } else if starts_with(PAUSE_PREFIX, word) || PAUSE_WORDS.contains(&word) {
        Some(Command::TogglePause)
    } else if starts_with(UP_PREFIX, word)
        || ends(UP_ENDING)
        || UP_WORDS.contains(&word)
        || pair(UP_PHRASES)
    {
        Some(Command::VolumeUp)
    } else if starts_with(DOWN_PREFIX, word) || ends(DOWN_ENDING) || DOWN_WORDS.contains(&word) {
        Some(Command::VolumeDown)
    } else if starts_with(NEXT_PREFIX, word) || NEXT_WORDS.contains(&word) {
        Some(Command::NextTrack)
    } else if starts_with(PREV_PREFIX, word) || PREV_WORDS.contains(&word) {
        Some(Command::PreviousTrack)
    } else if starts_with(MUTE_PREFIX, word) || MUTE_WORDS.contains(&word) || pair(MUTE_PHRASES) {
        Some(Command::ToggleMute)
    } else if starts_with(FULL_PREFIX, word) || FULL_WORDS.contains(&word) || pair(FULL_PHRASES) {
        Some(Command::ToggleFullscreen)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_insensitive() {
        assert_eq!(parse("ПЕРЕМОТАЙ"), Some(Command::SeekForward));
        assert_eq!(parse("Пауза"), Some(Command::TogglePause));
        assert_eq!(parse("ГРОМЧЕ!"), Some(Command::VolumeUp));
        assert_eq!(parse("Тише"), Some(Command::VolumeDown));
        assert_eq!(parse("НАЗАД"), Some(Command::SeekBackward));
        assert_eq!(parse("Следующий"), Some(Command::NextTrack));
    }

    #[test]
    fn punctuation_and_spaces() {
        assert_eq!(parse("  перемотай!!!  "), Some(Command::SeekForward));
        assert_eq!(parse("...пауза..."), Some(Command::TogglePause));
        assert_eq!(parse("громче,"), Some(Command::VolumeUp));
        assert_eq!(parse("??? !!!"), None);
    }

    #[test]
    fn yo_letter() {
        // «вперёд» после нормализации становится «вперед».
        assert_eq!(parse("вперёд"), Some(Command::SeekForward));
        assert_eq!(parse("Вперёд!"), Some(Command::SeekForward));
        assert_eq!(parse("пауза, вперёд"), Some(Command::TogglePause));
    }

    #[test]
    fn seek_forward() {
        assert_eq!(parse("перемотай на десять секунд вперёд"), Some(Command::SeekForward));
        assert_eq!(parse("перемотать"), Some(Command::SeekForward));
        assert_eq!(parse("перемотаю"), Some(Command::SeekForward));
        assert_eq!(parse("промотай"), Some(Command::SeekForward));
        assert_eq!(parse("промотать"), Some(Command::SeekForward));
        assert_eq!(parse("дальше"), Some(Command::SeekForward));
        assert_eq!(parse("скип"), Some(Command::SeekForward));
        assert_eq!(parse("скипни"), Some(Command::SeekForward));
    }

    #[test]
    fn seek_backward() {
        assert_eq!(parse("назад"), Some(Command::SeekBackward));
        assert_eq!(parse("Назад!"), Some(Command::SeekBackward));
        assert_eq!(parse("отмотай"), Some(Command::SeekBackward));
        assert_eq!(parse("отмотать немного"), Some(Command::SeekBackward));
        assert_eq!(parse("обратно"), Some(Command::SeekBackward));
        assert_eq!(parse("rewind"), Some(Command::SeekBackward));
        // «перемотай» левее, но «назад» важнее.
        assert_eq!(parse("перемотай назад"), Some(Command::SeekBackward));
        assert_eq!(parse("перемотай обратно"), Some(Command::SeekBackward));
    }

    #[test]
    fn toggle_pause() {
        assert_eq!(parse("поставь на паузу"), Some(Command::TogglePause));
        assert_eq!(parse("пауза"), Some(Command::TogglePause));
        assert_eq!(parse("останови"), Some(Command::TogglePause));
        assert_eq!(parse("остановить запись"), Some(Command::TogglePause));
        assert_eq!(parse("остановись"), Some(Command::TogglePause));
        assert_eq!(parse("продолжи"), Some(Command::TogglePause));
        assert_eq!(parse("продолжай"), Some(Command::TogglePause));
        assert_eq!(parse("возобнови"), Some(Command::TogglePause));
        assert_eq!(parse("плей"), Some(Command::TogglePause));
        assert_eq!(parse("стоп"), Some(Command::TogglePause));
    }

    #[test]
    fn english_keywords() {
        assert_eq!(parse("play"), Some(Command::TogglePause));
        assert_eq!(parse("Pause"), Some(Command::TogglePause));
        assert_eq!(parse("resume"), Some(Command::TogglePause));
        assert_eq!(parse("louder"), Some(Command::VolumeUp));
        assert_eq!(parse("quieter"), Some(Command::VolumeDown));
        assert_eq!(parse("next"), Some(Command::NextTrack));
        assert_eq!(parse("previous"), Some(Command::PreviousTrack));
        assert_eq!(parse("mute"), Some(Command::ToggleMute));
        assert_eq!(parse("unmute"), Some(Command::ToggleMute));
        assert_eq!(parse("fullscreen"), Some(Command::ToggleFullscreen));
    }

    #[test]
    fn volume_up() {
        assert_eq!(parse("сделай погромче"), Some(Command::VolumeUp));
        assert_eq!(parse("громче"), Some(Command::VolumeUp));
        assert_eq!(parse("прибавь звук"), Some(Command::VolumeUp));
        assert_eq!(parse("прибавить громкости"), Some(Command::VolumeUp));
        assert_eq!(parse("увеличь громкость"), Some(Command::VolumeUp));
        assert_eq!(parse("громкость выше"), Some(Command::VolumeUp));
        assert_eq!(parse("сделай громкость выше"), Some(Command::VolumeUp));
    }

    #[test]
    fn volume_down() {
        assert_eq!(parse("звук тише"), Some(Command::VolumeDown));
        assert_eq!(parse("потише"), Some(Command::VolumeDown));
        assert_eq!(parse("убавь громкость"), Some(Command::VolumeDown));
        assert_eq!(parse("убавить звук"), Some(Command::VolumeDown));
        assert_eq!(parse("уменьши громкость"), Some(Command::VolumeDown));
        assert_eq!(parse("уменьшить звук"), Some(Command::VolumeDown));
        assert_eq!(parse("сбавь звук"), Some(Command::VolumeDown));
    }

    #[test]
    fn next_and_previous() {
        assert_eq!(parse("следующий"), Some(Command::NextTrack));
        assert_eq!(parse("следующее видео"), Some(Command::NextTrack));
        assert_eq!(parse("следующая"), Some(Command::NextTrack));
        assert_eq!(parse("некст"), Some(Command::NextTrack));
        assert_eq!(parse("предыдущий"), Some(Command::PreviousTrack));
        assert_eq!(parse("предыдущее"), Some(Command::PreviousTrack));
        assert_eq!(parse("предыдущую"), Some(Command::PreviousTrack));
        assert_eq!(parse("prev"), Some(Command::PreviousTrack));
    }

    #[test]
    fn toggle_mute() {
        assert_eq!(parse("выключи звук"), Some(Command::ToggleMute));
        assert_eq!(parse("Включи звук!"), Some(Command::ToggleMute));
        assert_eq!(parse("звук выключи"), Some(Command::ToggleMute));
        assert_eq!(parse("убери звук"), Some(Command::ToggleMute));
        assert_eq!(parse("верни звук"), Some(Command::ToggleMute));
        assert_eq!(parse("без звука"), Some(Command::ToggleMute));
        assert_eq!(parse("заглуши"), Some(Command::ToggleMute));
        assert_eq!(parse("заглушить звук"), Some(Command::ToggleMute));
        assert_eq!(parse("тишина"), Some(Command::ToggleMute));
    }

    #[test]
    fn toggle_fullscreen() {
        assert_eq!(parse("во весь экран"), Some(Command::ToggleFullscreen));
        assert_eq!(parse("на весь экран"), Some(Command::ToggleFullscreen));
        assert_eq!(parse("полный экран"), Some(Command::ToggleFullscreen));
        assert_eq!(parse("полноэкранный"), Some(Command::ToggleFullscreen));
        assert_eq!(parse("фулскрин"), Some(Command::ToggleFullscreen));
    }

    #[test]
    fn no_command() {
        assert_eq!(parse("привет как дела"), None);
        assert_eq!(parse("громкость"), None);
        assert_eq!(parse("выше"), None);
        assert_eq!(parse("hello world"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
        // Слова, лишь похожие на ключевые, не срабатывают.
        assert_eq!(parse("паутина, перемотка, стопка"), None);
        assert_eq!(parse("выключи свет"), None);
        assert_eq!(parse("экран"), None);
        assert_eq!(parse("включи"), None);
        assert_eq!(parse("звук"), None);
    }

    #[test]
    fn leftmost_command_wins() {
        assert_eq!(parse("громче пауза"), Some(Command::VolumeUp));
        assert_eq!(parse("пауза громче"), Some(Command::TogglePause));
        assert_eq!(parse("тише, перемотай"), Some(Command::VolumeDown));
        assert_eq!(parse("перемотай, тише"), Some(Command::SeekForward));
        assert_eq!(parse("громкость выше, пауза"), Some(Command::VolumeUp));
        assert_eq!(parse("пауза, громкость выше"), Some(Command::TogglePause));
        assert_eq!(parse("следующий, громче"), Some(Command::NextTrack));
        assert_eq!(parse("громче, следующий"), Some(Command::VolumeUp));
        // «Назад» важнее всего остального, где бы ни стояло.
        assert_eq!(parse("пауза, назад"), Some(Command::SeekBackward));
        assert_eq!(parse("назад пауза"), Some(Command::SeekBackward));
    }

    #[test]
    fn hotwords_are_parsed() {
        let expected = [
            Command::SeekForward,
            Command::SeekBackward,
            Command::TogglePause,
            Command::VolumeUp,
            Command::VolumeDown,
            Command::NextTrack,
            Command::PreviousTrack,
            Command::ToggleMute,
            Command::ToggleFullscreen,
        ];
        for (word, cmd) in HOTWORDS.iter().zip(expected) {
            assert_eq!(parse(word), Some(cmd), "hotword «{word}»");
        }
    }
}
