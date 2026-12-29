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
    /// «быстрее» — ускорить воспроизведение (Shift+.).
    SpeedUp,
    /// «медленнее» — замедлить воспроизведение (Shift+,).
    SpeedDown,
    /// «следующая вкладка» — Ctrl+Tab.
    TabNext,
    /// «предыдущая вкладка» — Ctrl+Shift+Tab.
    TabPrev,
    /// «сверни всё» / «на рабочий стол» — Win+D (свернуть/показать окна).
    ShowDesktop,
    /// «обнови» — обновить страницу (F5).
    RefreshPage,
    /// «заблокируй» — заблокировать ПК (Win+L).
    LockPc,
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
    "быстрее",
    "медленнее",
    "обнови",
    "заблокируй",
    "Рэм",
];

/// Слово-активатор (wake word): команды принимаются только после него. «Рэм» — от remote.
/// Варианты — как его может написать распознаватель: «рем» (через «е») и «рым».
pub const WAKE_WORDS: &[&str] = &["рэм", "рем", "рым"];

/// Результат разбора фразы с учётом слова-активатора.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parsed {
    /// Ни активатора, ни команды.
    None,
    /// Есть активатор, но команды после него в этой же фразе нет («Рэм»).
    Wake,
    /// Активатор и команда сразу после него: «Рэм, пауза».
    WakeCommand(Command),
    /// Команда без активатора — сработает, только если окно после «Рэм» уже открыто.
    Command(Command),
}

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

// SpeedUp: (по)быстрее, ускорь/ускорить, faster.
const SPEED_UP_PREFIX: &[&str] = &["ускорь", "ускорить"];
const SPEED_UP_ENDING: &[&str] = &["быстрее"];
const SPEED_UP_WORDS: &[&str] = &["faster"];

// SpeedDown: (по)медленнее, замедли/замедлить, slower.
const SPEED_DOWN_PREFIX: &[&str] = &["замедли", "замедлить"];
const SPEED_DOWN_ENDING: &[&str] = &["медленнее"];
const SPEED_DOWN_WORDS: &[&str] = &["slower"];

// RefreshPage: обнови/обновить, refresh. («обновление» не подходит — стем «обнови».)
const REFRESH_PREFIX: &[&str] = &["обнови"];
const REFRESH_WORDS: &[&str] = &["refresh"];

// LockPc: заблокируй/заблокировать, lock. («заблокирован» не подходит.)
const LOCK_PREFIX: &[&str] = &["заблокируй", "заблокироват"];
const LOCK_WORDS: &[&str] = &["lock"];

// ShowDesktop: «рабочий стол», «сверни/свернуть/разверни всё», «сверни окна».
const DESKTOP_PHRASES: &[(&str, &str)] = &[
    ("рабочий", "стол"),
    ("сверни", "все"),
    ("свернуть", "все"),
    ("разверни", "все"),
    ("сверни", "окна"),
];

// Вкладки: «следующая/предыдущая вкладка» в любом падеже (сравнение по стемам).
// Проверяется раньше одиночных слов: «следующая вкладка» — это вкладка, а не следующий трек.
const TAB_PAIRS: &[(&str, &str, Command)] = &[
    ("следующ", "вкладк", Command::TabNext),
    ("предыдущ", "вкладк", Command::TabPrev),
];

/// Возвращает команду, если в тексте есть её ключевое слово (без учёта активатора).
/// В самой программе используется только в тестах — рабочий разбор идёт через
/// `parse_with_wake`.
#[cfg(test)]
pub fn parse(text: &str) -> Option<Command> {
    let norm = normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();
    parse_words(&words)
}

/// Разбирает фразу с учётом слова-активатора «Рэм»: команда после него в той же фразе
/// (`WakeCommand`) или отдельной фразой (`Command` — сработает, если окно уже открыто).
/// Команда до активатора не считается: «пауза, Рэм» — это только активация.
pub fn parse_with_wake(text: &str) -> Parsed {
    let norm = normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();
    if let Some(pos) = words.iter().position(|w| WAKE_WORDS.contains(w)) {
        return match parse_words(&words[pos + 1..]) {
            Some(cmd) => Parsed::WakeCommand(cmd),
            None => Parsed::Wake,
        };
    }
    match parse_words(&words) {
        Some(cmd) => Parsed::Command(cmd),
        None => Parsed::None,
    }
}

/// Команда в уже нормализованных словах. Сначала особые пары («следующая вкладка»),
/// затем «назад»/«отмотай» (они важнее остальных: «перемотай назад» — это именно
/// назад), в остальном побеждает самое левое ключевое слово.
fn parse_words(words: &[&str]) -> Option<Command> {
    for w in words.windows(2) {
        for &(a, b, cmd) in TAB_PAIRS {
            if w[0].starts_with(a) && w[1].starts_with(b) {
                return Some(cmd);
            }
        }
    }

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
    } else if ends(SPEED_UP_ENDING)
        || starts_with(SPEED_UP_PREFIX, word)
        || SPEED_UP_WORDS.contains(&word)
    {
        Some(Command::SpeedUp)
    } else if ends(SPEED_DOWN_ENDING)
        || starts_with(SPEED_DOWN_PREFIX, word)
        || SPEED_DOWN_WORDS.contains(&word)
    {
        Some(Command::SpeedDown)
    } else if starts_with(REFRESH_PREFIX, word) || REFRESH_WORDS.contains(&word) {
        Some(Command::RefreshPage)
    } else if starts_with(LOCK_PREFIX, word) || LOCK_WORDS.contains(&word) {
        Some(Command::LockPc)
    } else if pair(DESKTOP_PHRASES) {
        Some(Command::ShowDesktop)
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
        assert_eq!(parse("Быстрее!"), Some(Command::SpeedUp));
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
        assert_eq!(parse("faster"), Some(Command::SpeedUp));
        assert_eq!(parse("slower"), Some(Command::SpeedDown));
        assert_eq!(parse("refresh"), Some(Command::RefreshPage));
        assert_eq!(parse("lock"), Some(Command::LockPc));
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
    fn speed_controls() {
        assert_eq!(parse("быстрее"), Some(Command::SpeedUp));
        assert_eq!(parse("побыстрее"), Some(Command::SpeedUp));
        assert_eq!(parse("ускорь"), Some(Command::SpeedUp));
        assert_eq!(parse("ускорь видео"), Some(Command::SpeedUp));
        assert_eq!(parse("медленнее"), Some(Command::SpeedDown));
        assert_eq!(parse("помедленнее"), Some(Command::SpeedDown));
        assert_eq!(parse("замедли"), Some(Command::SpeedDown));
        assert_eq!(parse("замедлить видео"), Some(Command::SpeedDown));
    }

    #[test]
    fn tabs() {
        assert_eq!(parse("следующая вкладка"), Some(Command::TabNext));
        assert_eq!(parse("следующую вкладку"), Some(Command::TabNext));
        assert_eq!(parse("переключи на следующую вкладку"), Some(Command::TabNext));
        assert_eq!(parse("предыдущая вкладка"), Some(Command::TabPrev));
        assert_eq!(parse("предыдущую вкладку"), Some(Command::TabPrev));
        // Без слова «вкладка» — обычные команды треков.
        assert_eq!(parse("следующий"), Some(Command::NextTrack));
        assert_eq!(parse("следующая"), Some(Command::NextTrack));
        assert_eq!(parse("предыдущий"), Some(Command::PreviousTrack));
        assert_eq!(parse("вкладка"), None);
    }

    #[test]
    fn desktop_lock_refresh() {
        assert_eq!(parse("сверни всё"), Some(Command::ShowDesktop));
        assert_eq!(parse("Сверни все окна!"), Some(Command::ShowDesktop));
        assert_eq!(parse("разверни всё"), Some(Command::ShowDesktop));
        assert_eq!(parse("на рабочий стол"), Some(Command::ShowDesktop));
        assert_eq!(parse("рабочий стол"), Some(Command::ShowDesktop));
        assert_eq!(parse("заблокируй"), Some(Command::LockPc));
        assert_eq!(parse("заблокируй компьютер"), Some(Command::LockPc));
        assert_eq!(parse("заблокировать экран"), Some(Command::LockPc));
        assert_eq!(parse("обнови"), Some(Command::RefreshPage));
        assert_eq!(parse("обнови страницу"), Some(Command::RefreshPage));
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
        assert_eq!(parse("сверни"), None);
        assert_eq!(parse("рабочий"), None);
        assert_eq!(parse("обновление"), None);
        assert_eq!(parse("ускорение"), None);
        assert_eq!(parse("замедление"), None);
        assert_eq!(parse("заблокирован"), None);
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
        assert_eq!(parse("быстрее, пауза"), Some(Command::SpeedUp));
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
            Command::SpeedUp,
            Command::SpeedDown,
            Command::RefreshPage,
            Command::LockPc,
        ];
        // Слова-команды из hotwords разбираются в свои команды.
        let command_words: Vec<&&str> = HOTWORDS
            .iter()
            .filter(|w| {
                let lower = w.to_lowercase();
                !WAKE_WORDS.contains(&lower.as_str())
            })
            .collect();
        assert_eq!(command_words.len(), expected.len());
        for (word, cmd) in command_words.into_iter().zip(expected) {
            assert_eq!(parse(word), Some(cmd), "hotword «{word}»");
        }
        // Слово-активатор тоже в hotwords: оно даёт Wake, а не команду.
        assert!(HOTWORDS.iter().any(|w| WAKE_WORDS.contains(&w.to_lowercase().as_str())));
        assert_eq!(parse_with_wake("рэм"), Parsed::Wake);
    }

    #[test]
    fn wake_word() {
        use Command as C;
        use Parsed::{Command as Cmd, None as Nothing, Wake, WakeCommand};
        assert_eq!(parse_with_wake("Рэм"), Wake);
        assert_eq!(parse_with_wake("Рэм."), Wake);
        assert_eq!(parse_with_wake("рем"), Wake);
        assert_eq!(parse_with_wake("рым"), Wake);
        // Так распознаватель иногда пишет «Рэм, пауза» через дефис.
        assert_eq!(parse_with_wake("Рым-пауза."), WakeCommand(C::TogglePause));
        assert_eq!(parse_with_wake("Рэм, пауза"), WakeCommand(C::TogglePause));
        assert_eq!(parse_with_wake("Рэм пауза"), WakeCommand(C::TogglePause));
        assert_eq!(
            parse_with_wake("Рэм, перемотай на десять секунд вперёд"),
            WakeCommand(C::SeekForward)
        );
        assert_eq!(parse_with_wake("Рэм, выключи звук"), WakeCommand(C::ToggleMute));
        assert_eq!(parse_with_wake("Рэм, назад"), WakeCommand(C::SeekBackward));
        assert_eq!(parse_with_wake("Рэм, следующая вкладка"), WakeCommand(C::TabNext));
        // Команда без активатора — отдельный вариант.
        assert_eq!(parse_with_wake("пауза"), Cmd(C::TogglePause));
        assert_eq!(parse_with_wake("перемотай"), Cmd(C::SeekForward));
        // Активатор без команды и команда до активатора — только активация.
        assert_eq!(parse_with_wake("Рэм, привет"), Wake);
        assert_eq!(parse_with_wake("пауза, Рэм"), Wake);
        assert_eq!(parse_with_wake("просто текст"), Nothing);
        // «рэм»/«рем» внутри слова — не активатор.
        assert_eq!(parse_with_wake("рэмонт"), Nothing);
        assert_eq!(parse_with_wake("ремонт"), Nothing);
    }
}
