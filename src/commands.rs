//! Распознанный текст → команды. Чистая логика, без ввода-вывода.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// «перемотай» — +10 секунд вперёд.
    SeekForward,
    /// «назад» — −10 секунд назад.
    SeekBackward,
    /// «в начало» — в начало ролика (клавиша `0` в YouTube).
    SeekStart,
    /// «пауза» — play/pause.
    TogglePause,
    /// «стоп» — остановить воспроизведение (медиа-клавиша stop).
    StopPlayback,
    VolumeUp,
    VolumeDown,
    /// «громкость на 50» — установить громкость 0–100 %.
    SetVolume(u8),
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
    "стоп",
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

/// Результат разбора фразы: есть ли слово-активатор и какие команды после него.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    /// Встретилось слово-активатор («Рэм»).
    pub wake: bool,
    /// Команды в порядке произнесения (после активатора, если он есть).
    pub commands: Vec<Command>,
}

// Словари ключевых слов — всё в одном месте. Слова записаны в нормализованном виде
// (строчные, «ё» → «е»). Стемы — простое начало/конец слова, без морфологии.

// SeekForward: перемота(й/ть/ю), промота(й/ть/ю), вперёд, дальше, скип, скипни.
const SEEK_PREFIX: &[&str] = &["перемота", "промота"];
const SEEK_WORDS: &[&str] = &["вперед", "дальше", "скип", "скипни"];

// SeekBackward: отмота(й/ть), назад, обратно, rewind, back.
// «Перемотай назад» — это назад, а не вперёд (см. parse_commands).
const BACK_PREFIX: &[&str] = &["отмота"];
const BACK_WORDS: &[&str] = &["назад", "обратно", "back", "rewind"];

// SeekStart: «в начало», «с начала», «на начало».
const START_PHRASES: &[(&str, &str)] = &[("в", "начало"), ("с", "начала"), ("на", "начало")];

// TogglePause: пауз(а/у/ы), останов(и/ить/ись), продолж(и/ить/ай), возобнов(и), плей…
const PAUSE_PREFIX: &[&str] = &["пауз", "останов", "продолж", "возобнов"];
const PAUSE_WORDS: &[&str] = &["плей", "play", "pause", "resume"];

// StopPlayback: стоп, stop.
const STOP_WORDS: &[&str] = &["стоп", "stop"];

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

/// Разбирает фразу с учётом слова-активатора «Рэм»: команды после него в той же фразе
/// или отдельно (сработают, если окно активации уже открыто). Команда до активатора
/// не считается: «пауза, Рэм» — это только активация.
pub fn parse_with_wake(text: &str) -> Parsed {
    let norm = normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();
    if let Some(pos) = words.iter().position(|w| WAKE_WORDS.contains(w)) {
        Parsed {
            wake: true,
            commands: parse_commands(&words[pos + 1..]),
        }
    } else {
        Parsed {
            wake: false,
            commands: parse_commands(&words),
        }
    }
}

/// Все команды в нормализованных словах, в порядке произнесения. Понимает несколько
/// команд во фразе («пауза и тише»), фразы из двух слов и абсолютную громкость.
fn parse_commands(words: &[&str]) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        let next = words.get(i + 1).copied();
        let next2 = words.get(i + 2).copied();

        // «Назад» / «отмотай» — всегда назад.
        if is_back(word) {
            push_cmd(&mut out, Command::SeekBackward);
            i += 1;
            continue;
        }
        // Вкладки: «следующая/предыдущая вкладка» (любой падеж — по стемам).
        if let Some(next) = next
            && let Some(&(_, _, cmd)) = TAB_PAIRS
                .iter()
                .find(|(a, b, _)| word.starts_with(a) && next.starts_with(b))
        {
            push_cmd(&mut out, cmd);
            i += 2;
            continue;
        }
        // Абсолютная громкость: «громкость на 50», «звук 70».
        if let Some((pct, used)) = parse_set_volume(word, next, next2) {
            push_cmd(&mut out, Command::SetVolume(pct));
            i += used;
            continue;
        }
        if let Some(cmd) = match_word(word, next) {
            // Фраза из двух слов («выключи звук», «громкость выше»), если само слово
            // команду не даёт.
            let two_word = match_word(word, None) != Some(cmd);
            // «Перемотай назад» — это назад, а не вперёд.
            if cmd == Command::SeekForward && next.is_some_and(is_back) {
                push_cmd(&mut out, Command::SeekBackward);
                i += 2;
            } else {
                push_cmd(&mut out, cmd);
                i += if two_word { 2 } else { 1 };
            }
            continue;
        }
        i += 1;
    }
    out
}

/// Одинаковые подряд команды схлопываются: «перемотай … вперёд» — один раз, а не два.
fn push_cmd(out: &mut Vec<Command>, cmd: Command) {
    if out.last() != Some(&cmd) {
        out.push(cmd);
    }
}

fn is_back(word: &str) -> bool {
    starts_with(BACK_PREFIX, word) || BACK_WORDS.contains(&word)
}

/// «Громкость на 50» / «звук 70»: число 0–100 и сколько слов оно занимает.
fn parse_set_volume(word: &str, next: Option<&str>, next2: Option<&str>) -> Option<(u8, usize)> {
    if !matches!(word, "громкость" | "звук") {
        return None;
    }
    match next? {
        "на" => percent(next2?).map(|p| (p, 3)),
        other => percent(other).map(|p| (p, 2)),
    }
}

/// Число 0..=100 из токена («50» → 50); иначе None.
fn percent(token: &str) -> Option<u8> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: u16 = token.parse().ok()?;
    (v <= 100).then_some(v as u8)
}

/// Строчные буквы, «ё» → «е», пунктуация (любой не-буквенный символ) → пробел.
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
    } else if STOP_WORDS.contains(&word) {
        Some(Command::StopPlayback)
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
    } else if pair(START_PHRASES) {
        Some(Command::SeekStart)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Все команды из текста (без учёта активатора).
    fn all(text: &str) -> Vec<Command> {
        parse_with_wake(text).commands
    }

    /// Ровно одна команда из текста без активатора.
    fn one(text: &str) -> Command {
        let p = parse_with_wake(text);
        assert!(!p.wake, "не ждали активатор в «{text}»");
        assert_eq!(p.commands.len(), 1, "жду одну команду в «{text}»: {:?}", p.commands);
        p.commands[0]
    }

    #[test]
    fn case_insensitive() {
        assert_eq!(one("ПЕРЕМОТАЙ"), Command::SeekForward);
        assert_eq!(one("Пауза"), Command::TogglePause);
        assert_eq!(one("ГРОМЧЕ!"), Command::VolumeUp);
        assert_eq!(one("Тише"), Command::VolumeDown);
        assert_eq!(one("НАЗАД"), Command::SeekBackward);
        assert_eq!(one("Следующий"), Command::NextTrack);
        assert_eq!(one("Быстрее!"), Command::SpeedUp);
    }

    #[test]
    fn punctuation_and_spaces() {
        assert_eq!(one("  перемотай!!!  "), Command::SeekForward);
        assert_eq!(one("...пауза..."), Command::TogglePause);
        assert_eq!(one("громче,"), Command::VolumeUp);
        assert!(all("??? !!!").is_empty());
    }

    #[test]
    fn yo_letter() {
        // «вперёд» после нормализации становится «вперед».
        assert_eq!(one("Вперёд!"), Command::SeekForward);
        assert_eq!(all("пауза, вперёд"), vec![Command::TogglePause, Command::SeekForward]);
    }

    #[test]
    fn seek_forward() {
        assert_eq!(one("перемотай на десять секунд вперёд"), Command::SeekForward);
        assert_eq!(one("перемотать"), Command::SeekForward);
        assert_eq!(one("перемотаю"), Command::SeekForward);
        assert_eq!(one("промотай"), Command::SeekForward);
        assert_eq!(one("промотать"), Command::SeekForward);
        assert_eq!(one("дальше"), Command::SeekForward);
        assert_eq!(one("скип"), Command::SeekForward);
        assert_eq!(one("скипни"), Command::SeekForward);
    }

    #[test]
    fn seek_backward() {
        assert_eq!(one("назад"), Command::SeekBackward);
        assert_eq!(one("Назад!"), Command::SeekBackward);
        assert_eq!(one("отмотай"), Command::SeekBackward);
        assert_eq!(one("отмотать немного"), Command::SeekBackward);
        assert_eq!(one("обратно"), Command::SeekBackward);
        assert_eq!(one("rewind"), Command::SeekBackward);
        // «Перемотай» левее, но «назад» важнее.
        assert_eq!(one("перемотай назад"), Command::SeekBackward);
        assert_eq!(one("перемотай обратно"), Command::SeekBackward);
    }

    #[test]
    fn toggle_pause() {
        assert_eq!(one("поставь на паузу"), Command::TogglePause);
        assert_eq!(one("пауза"), Command::TogglePause);
        assert_eq!(one("останови"), Command::TogglePause);
        assert_eq!(one("остановить запись"), Command::TogglePause);
        assert_eq!(one("остановись"), Command::TogglePause);
        assert_eq!(one("продолжи"), Command::TogglePause);
        assert_eq!(one("продолжай"), Command::TogglePause);
        assert_eq!(one("возобнови"), Command::TogglePause);
        assert_eq!(one("плей"), Command::TogglePause);
    }

    #[test]
    fn stop_start() {
        // «Стоп» теперь отдельная команда (VK_MEDIA_STOP), а не пауза.
        assert_eq!(one("стоп"), Command::StopPlayback);
        assert_eq!(one("Stop!"), Command::StopPlayback);
        assert_eq!(one("в начало"), Command::SeekStart);
        assert_eq!(one("с начала"), Command::SeekStart);
        assert_eq!(one("на начало"), Command::SeekStart);
        assert_eq!(one("в начало видео"), Command::SeekStart);
        assert_eq!(all("в начало и тише"), vec![Command::SeekStart, Command::VolumeDown]);
    }

    #[test]
    fn absolute_volume() {
        assert_eq!(one("громкость на 50"), Command::SetVolume(50));
        assert_eq!(one("Громкость на 100!"), Command::SetVolume(100));
        assert_eq!(one("звук на 0"), Command::SetVolume(0));
        assert_eq!(one("звук 70"), Command::SetVolume(70));
        assert_eq!(all("громкость на 50 и тише"), vec![Command::SetVolume(50), Command::VolumeDown]);
        assert!(all("громкость на 150").is_empty());
        assert!(all("громкость на много").is_empty());
        // Прежние команды громкости не сломались.
        assert_eq!(one("громкость выше"), Command::VolumeUp);
        assert_eq!(one("убавь громкость"), Command::VolumeDown);
        assert_eq!(one("прибавь звук"), Command::VolumeUp);
        assert_eq!(one("выключи звук"), Command::ToggleMute);
    }

    #[test]
    fn english_keywords() {
        assert_eq!(one("play"), Command::TogglePause);
        assert_eq!(one("Pause"), Command::TogglePause);
        assert_eq!(one("resume"), Command::TogglePause);
        assert_eq!(one("louder"), Command::VolumeUp);
        assert_eq!(one("quieter"), Command::VolumeDown);
        assert_eq!(one("next"), Command::NextTrack);
        assert_eq!(one("previous"), Command::PreviousTrack);
        assert_eq!(one("mute"), Command::ToggleMute);
        assert_eq!(one("unmute"), Command::ToggleMute);
        assert_eq!(one("fullscreen"), Command::ToggleFullscreen);
        assert_eq!(one("faster"), Command::SpeedUp);
        assert_eq!(one("slower"), Command::SpeedDown);
        assert_eq!(one("refresh"), Command::RefreshPage);
        assert_eq!(one("lock"), Command::LockPc);
    }

    #[test]
    fn volume_up() {
        assert_eq!(one("сделай погромче"), Command::VolumeUp);
        assert_eq!(one("громче"), Command::VolumeUp);
        assert_eq!(one("прибавь звук"), Command::VolumeUp);
        assert_eq!(one("прибавить громкости"), Command::VolumeUp);
        assert_eq!(one("увеличь громкость"), Command::VolumeUp);
        assert_eq!(one("громкость выше"), Command::VolumeUp);
        assert_eq!(one("сделай громкость выше"), Command::VolumeUp);
    }

    #[test]
    fn volume_down() {
        assert_eq!(one("звук тише"), Command::VolumeDown);
        assert_eq!(one("потише"), Command::VolumeDown);
        assert_eq!(one("убавь громкость"), Command::VolumeDown);
        assert_eq!(one("убавить звук"), Command::VolumeDown);
        assert_eq!(one("уменьши громкость"), Command::VolumeDown);
        assert_eq!(one("уменьшить звук"), Command::VolumeDown);
        assert_eq!(one("сбавь звук"), Command::VolumeDown);
    }

    #[test]
    fn next_and_previous() {
        assert_eq!(one("следующий"), Command::NextTrack);
        assert_eq!(one("следующее видео"), Command::NextTrack);
        assert_eq!(one("следующая"), Command::NextTrack);
        assert_eq!(one("некст"), Command::NextTrack);
        assert_eq!(one("предыдущий"), Command::PreviousTrack);
        assert_eq!(one("предыдущее"), Command::PreviousTrack);
        assert_eq!(one("предыдущую"), Command::PreviousTrack);
        assert_eq!(one("prev"), Command::PreviousTrack);
    }

    #[test]
    fn toggle_mute() {
        assert_eq!(one("выключи звук"), Command::ToggleMute);
        assert_eq!(one("Включи звук!"), Command::ToggleMute);
        assert_eq!(one("звук выключи"), Command::ToggleMute);
        assert_eq!(one("убери звук"), Command::ToggleMute);
        assert_eq!(one("верни звук"), Command::ToggleMute);
        assert_eq!(one("без звука"), Command::ToggleMute);
        assert_eq!(one("заглуши"), Command::ToggleMute);
        assert_eq!(one("заглушить звук"), Command::ToggleMute);
        assert_eq!(one("тишина"), Command::ToggleMute);
    }

    #[test]
    fn toggle_fullscreen() {
        assert_eq!(one("во весь экран"), Command::ToggleFullscreen);
        assert_eq!(one("на весь экран"), Command::ToggleFullscreen);
        assert_eq!(one("полный экран"), Command::ToggleFullscreen);
        assert_eq!(one("полноэкранный"), Command::ToggleFullscreen);
        assert_eq!(one("фулскрин"), Command::ToggleFullscreen);
    }

    #[test]
    fn speed_controls() {
        assert_eq!(one("быстрее"), Command::SpeedUp);
        assert_eq!(one("побыстрее"), Command::SpeedUp);
        assert_eq!(one("ускорь"), Command::SpeedUp);
        assert_eq!(one("ускорь видео"), Command::SpeedUp);
        assert_eq!(one("медленнее"), Command::SpeedDown);
        assert_eq!(one("помедленнее"), Command::SpeedDown);
        assert_eq!(one("замедли"), Command::SpeedDown);
        assert_eq!(one("замедлить видео"), Command::SpeedDown);
    }

    #[test]
    fn tabs() {
        assert_eq!(one("следующая вкладка"), Command::TabNext);
        assert_eq!(one("следующую вкладку"), Command::TabNext);
        assert_eq!(one("переключи на следующую вкладку"), Command::TabNext);
        assert_eq!(one("предыдущая вкладка"), Command::TabPrev);
        assert_eq!(one("предыдущую вкладку"), Command::TabPrev);
        // Без слова «вкладка» — обычные команды треков.
        assert_eq!(one("следующий"), Command::NextTrack);
        assert_eq!(one("следующая"), Command::NextTrack);
        assert_eq!(one("предыдущий"), Command::PreviousTrack);
        assert!(all("вкладка").is_empty());
    }

    #[test]
    fn desktop_lock_refresh() {
        assert_eq!(one("сверни всё"), Command::ShowDesktop);
        assert_eq!(one("Сверни все окна!"), Command::ShowDesktop);
        assert_eq!(one("разверни всё"), Command::ShowDesktop);
        assert_eq!(one("на рабочий стол"), Command::ShowDesktop);
        assert_eq!(one("рабочий стол"), Command::ShowDesktop);
        assert_eq!(one("заблокируй"), Command::LockPc);
        assert_eq!(one("заблокируй компьютер"), Command::LockPc);
        assert_eq!(one("заблокировать экран"), Command::LockPc);
        assert_eq!(one("обнови"), Command::RefreshPage);
        assert_eq!(one("обнови страницу"), Command::RefreshPage);
    }

    #[test]
    fn no_command() {
        assert!(all("привет как дела").is_empty());
        assert!(all("громкость").is_empty());
        assert!(all("выше").is_empty());
        assert!(all("hello world").is_empty());
        assert!(all("").is_empty());
        assert!(all("   ").is_empty());
        // Слова, лишь похожие на ключевые, не срабатывают.
        assert!(all("паутина, перемотка, стопка").is_empty());
        assert!(all("выключи свет").is_empty());
        assert!(all("экран").is_empty());
        assert!(all("включи").is_empty());
        assert!(all("звук").is_empty());
        assert!(all("сверни").is_empty());
        assert!(all("рабочий").is_empty());
        assert!(all("обновление").is_empty());
        assert!(all("ускорение").is_empty());
        assert!(all("замедление").is_empty());
        assert!(all("заблокирован").is_empty());
    }

    #[test]
    fn multiple_commands_in_order() {
        use Command::*;
        assert_eq!(all("громче пауза"), vec![VolumeUp, TogglePause]);
        assert_eq!(all("пауза громче"), vec![TogglePause, VolumeUp]);
        assert_eq!(all("тише, перемотай"), vec![VolumeDown, SeekForward]);
        assert_eq!(all("перемотай, тише"), vec![SeekForward, VolumeDown]);
        assert_eq!(all("громкость выше, пауза"), vec![VolumeUp, TogglePause]);
        assert_eq!(all("пауза, громкость выше"), vec![TogglePause, VolumeUp]);
        assert_eq!(all("следующий, громче"), vec![NextTrack, VolumeUp]);
        assert_eq!(all("громче, следующий"), vec![VolumeUp, NextTrack]);
        assert_eq!(all("быстрее, пауза"), vec![SpeedUp, TogglePause]);
        assert_eq!(all("пауза, назад"), vec![TogglePause, SeekBackward]);
        assert_eq!(all("назад пауза"), vec![SeekBackward, TogglePause]);
        // Одинаковые подряд команды схлопываются в одну.
        assert_eq!(all("громче и громче"), vec![VolumeUp]);
        // Целая фраза с активатором: «Рэм, пауза и тише».
        assert_eq!(all("Рэм, пауза и тише"), vec![TogglePause, VolumeDown]);
        assert_eq!(
            all("Рэм, громкость на 50 и пауза"),
            vec![SetVolume(50), TogglePause]
        );
        assert_eq!(all("стоп и назад"), vec![StopPlayback, SeekBackward]);
    }

    #[test]
    fn wake_word() {
        use Command as C;
        let wake = |cmds: &[C]| Parsed { wake: true, commands: cmds.to_vec() };
        let plain = |cmds: &[C]| Parsed { wake: false, commands: cmds.to_vec() };

        assert_eq!(parse_with_wake("Рэм"), wake(&[]));
        assert_eq!(parse_with_wake("Рэм."), wake(&[]));
        assert_eq!(parse_with_wake("рем"), wake(&[]));
        assert_eq!(parse_with_wake("рым"), wake(&[]));
        assert_eq!(parse_with_wake("Рэм, пауза"), wake(&[C::TogglePause]));
        assert_eq!(parse_with_wake("Рэм пауза"), wake(&[C::TogglePause]));
        assert_eq!(
            parse_with_wake("Рэм, пауза и тише"),
            wake(&[C::TogglePause, C::VolumeDown])
        );
        // Так распознаватель иногда пишет «Рэм, пауза» через дефис.
        assert_eq!(parse_with_wake("Рым-пауза."), wake(&[C::TogglePause]));
        assert_eq!(
            parse_with_wake("Рэм, перемотай на десять секунд вперёд"),
            wake(&[C::SeekForward])
        );
        assert_eq!(parse_with_wake("Рэм, выключи звук"), wake(&[C::ToggleMute]));
        assert_eq!(parse_with_wake("Рэм, назад"), wake(&[C::SeekBackward]));
        assert_eq!(parse_with_wake("Рэм, следующая вкладка"), wake(&[C::TabNext]));
        assert_eq!(parse_with_wake("Рэм, громкость на 30"), wake(&[C::SetVolume(30)]));
        // Команда без активатора — отдельный случай.
        assert_eq!(parse_with_wake("пауза"), plain(&[C::TogglePause]));
        assert_eq!(parse_with_wake("перемотай"), plain(&[C::SeekForward]));
        // Активатор без команды и команда до активатора — только активация.
        assert_eq!(parse_with_wake("Рэм, привет"), wake(&[]));
        assert_eq!(parse_with_wake("пауза, Рэм"), wake(&[]));
        assert_eq!(parse_with_wake("просто текст"), plain(&[]));
        // «рэм»/«рем» внутри слова — не активатор.
        assert_eq!(parse_with_wake("рэмонт"), plain(&[]));
        assert_eq!(parse_with_wake("ремонт"), plain(&[]));
    }

    #[test]
    fn hotwords_are_parsed() {
        use Command::*;
        let expected = [
            SeekForward,
            SeekBackward,
            TogglePause,
            StopPlayback,
            VolumeUp,
            VolumeDown,
            NextTrack,
            PreviousTrack,
            ToggleMute,
            ToggleFullscreen,
            SpeedUp,
            SpeedDown,
            RefreshPage,
            LockPc,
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
            assert_eq!(one(word), cmd, "hotword «{word}»");
        }
        // Слово-активатор тоже в hotwords: оно даёт wake, а не команду.
        assert!(HOTWORDS.iter().any(|w| WAKE_WORDS.contains(&w.to_lowercase().as_str())));
        assert_eq!(parse_with_wake("рэм"), Parsed { wake: true, commands: vec![] });
    }
}
