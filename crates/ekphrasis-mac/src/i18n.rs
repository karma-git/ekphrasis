//! System language selection and UI strings. User text and photo metadata stay untouched.
#[cfg(target_os = "macos")]
use core_foundation::array::{CFArray, CFArrayRef};
#[cfg(target_os = "macos")]
use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
#[cfg(target_os = "macos")]
use core_foundation::string::CFString;
use std::sync::OnceLock;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Russian,
    English,
}
static LANGUAGE: OnceLock<Language> = OnceLock::new();
#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFLocaleCopyPreferredLanguages() -> CFArrayRef;
}
pub fn select(preferred: &[String]) -> Language {
    if preferred
        .first()
        .is_some_and(|s| s.split(['-', '_', '.', '@']).next() == Some("ru"))
    {
        Language::Russian
    } else {
        Language::English
    }
}
#[cfg(target_os = "macos")]
pub fn init() {
    let raw = unsafe { CFLocaleCopyPreferredLanguages() };
    let preferred = if raw.is_null() {
        Vec::new()
    } else {
        let array: CFArray<CFString> = unsafe { CFArray::wrap_under_get_rule(raw) };
        let strings = array.iter().map(|s| s.to_string()).collect();
        unsafe {
            CFRelease(raw as CFTypeRef);
        }
        strings
    };
    let _ = LANGUAGE.set(select(&preferred));
}
#[cfg(target_os = "linux")]
pub fn init() {
    let preferred = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty());
    let _ = LANGUAGE.set(select(preferred.as_slice()));
}
pub fn language() -> Language {
    *LANGUAGE.get().unwrap_or(&Language::Russian)
}
pub fn choose<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if language() == Language::Russian {
        ru
    } else {
        en
    }
}
pub fn tr(s: &str) -> &str {
    translate(language(), s)
}
pub fn translate(language: Language, s: &str) -> &str {
    if language == Language::Russian {
        return s;
    }
    match s {
"О Ekphrasis" => "About Ekphrasis",
"Настройки…" => "Settings…",
"Скрыть Ekphrasis" => "Hide Ekphrasis",
"Скрыть остальные" => "Hide Others",
"Показать все" => "Show All",
"Выйти из Ekphrasis" => "Quit Ekphrasis",
"Файл" => "File",
"Открыть фото…" => "Open Photos…",
"Экспорт…" => "Export…",
"Правка" => "Edit",
"Отменить штрих" => "Undo Stroke",
"Вид" => "View",
"Галерея" => "Gallery",
"Стили" => "Styles",
"Полный экран" => "Full Screen",
"Окно" => "Window",
"Свернуть" => "Minimize",
"На этой папке уже работает другое окно Ekphrasis" => "Another Ekphrasis window is already using this folder",
"Открыть фото" => "Open Photos",
"Изображения" => "Images",
"Выберите папку Ekphrasis" => "Choose a Ekphrasis Folder",
"Настройки не сохранились: {e}" => "Could not save settings: {e}",
"Папка не открылась: {e}" => "Could not open folder: {e}",
"Папка сменится, когда закончатся задачи" => "The folder will change when all jobs finish",
"Приложение закроется, когда закончатся задачи" => "The app will close when all jobs finish",
"Открываю папку…" => "Opening folder…",
"Настройки" => "Settings",
"Идут задачи: {jobs}" => "Running jobs: {jobs}",
"Выберите папку Ekphrasis: в ней лежат data/, styles/ и models/. Новая папка тоже подойдёт." => "Choose a Ekphrasis folder containing data/, styles/ and models/. You can also choose a new folder.",
"Выбрать папку…" => "Choose Folder…",
"Открыть" => "Open",
"Загрузка" => "Loading",
"В галерею" => "Back to Gallery",
"Закрыть" => "Close",
"Идут задачи: {n}. Выйти сейчас?" => "Running jobs: {n}. Quit now?",
"Отменить и выйти" => "Cancel Jobs and Quit",
"Не выходить" => "Stay",
"Идут задачи: {n}. Сменить папку на {}?" => "Running jobs: {n}. Switch folder to {}?",
"Отменить и сменить" => "Cancel Jobs and Switch",
"Не менять" => "Keep Folder",
"Дождаться" => "Wait",
"Что должно быть на месте (необязательно)" => "What should replace the area (optional)",
"Заново скомпилировать стиль через ИИ" => "Recompile style using AI",
"🎨 Генерация по эталону и описанию" => "🎨 Generate from reference and description",
"Описание стиля для ИИ" => "Style description for AI",
"ИИ заново скомпилирует изменённые шаги." => "AI will recompile the edited steps.",
"🧐 Проверка ИИ по шкале 1–10 и повторная генерация с учётом замечаний" => "🧐 AI review with a score of 1–10 and regeneration using feedback",
"ИИ скомпилирует описание стиля" => "AI will compile the style description",
"Codex CLI не найден — см. Настройки → Окружение" => "Codex CLI not found — see Settings → Environment",
"Внутренняя ошибка, подробности в журнале" => "Internal error; see the log for details",
"fake: работаю" => "fake: working",
"Отменено" => "Cancelled",
"скрипт" => "script",
"генеративный" => "generative",
"Выберите фото" => "Select photos",
"PNG, JPEG, WebP, HEIC — можно перетащить в окно" => "PNG, JPEG, WebP, HEIC — drop files here",
"Отредактируйте фото и нажмите «Сохранить как стиль», чтобы применять его пакетно" => "Edit a photo and choose Save as Style to apply it to a batch",
"Применить стиль к выбранным" => "Apply Style to Selection",
"Выбрано: {}" => "Selected: {}",
"от оригинала" => "from original",
"выбрать все" => "select all",
"Пока пусто — загрузите фотографию." => "No photos yet — import a photo.",
"{} правок{}" => "{} edits{}",
"до" => "before",
"после (эталон)" => "after (reference)",
"тестовое изображение" => "test image",
"результат рецепта" => "Recipe result",
"Порог — от 1 до 10, попыток — от 1 до 4" => "Threshold: 1–10; attempts: 1–4",
"Новые файлы не загрузились" => "Could not import new files",
"Загрузка…" => "Loading…",
"← Стили" => "← Styles",
"Перекомпилировать" => "Recompile",
"Дублировать" => "Duplicate",
"Копия со скриптом и LUT; её можно менять, оригинал не трогается" => "A copy with the script and LUT; edit it, the original stays as is",
"Изменить имя и шаги" => "Edit name and steps",
"По одному шагу на строку" => "One step per line",
"Изменённые шаги заново компилируются через Codex." => "Changed steps are recompiled with Codex.",
"Копия стиля" => "Copy of style",
"Заново попросить Codex построить пайплайн" => "Ask Codex to rebuild the pipeline",
"Удалить" => "Delete",
"Шаги" => "Steps",
"фото" => "photo",
"Из фото" => "From Photo",
"версия v{ver}" => "version v{ver}",
"Как применяется" => "How It Works",
"⚡ рецепт style.json — локально, секунды, одинаково на всех фото" => "⚡ style.json recipe — local, seconds, consistent across photos",
"🎛 только LUT — чистый цвет/тон без зерна, виньетки и кропа; мгновенно" => "🎛 LUT only — color and tone without grain, vignette or crop; instant",
"🎨 генеративно через Codex — эталон + описание, ~1–3 мин на фото" => "🎨 Generative Codex — reference and description, ~1–3 min per photo",
" · отличие от полного скрипта ≈ {m}/255 (зерно, виньетка)" => " · difference from full script ≈ {m}/255 (grain, vignette)",
"⬇ Сохранить LUT (.cube)…" => "⬇ Save LUT (.cube)…",
"для Lightroom / Photoshop / DaVinci / ffmpeg{mae}" => "for Lightroom / Photoshop / DaVinci / ffmpeg{mae}",
"Запечь LUT из рецепта" => "Bake LUT from recipe",
"Описание стиля для Codex" => "Style Description for Codex",
"Показать style.json" => "Show style.json",
"⏳ Компиляция…" => "⏳ Compiling…",
"Журнал компиляции" => "Compilation Log",
"Удалить стиль?" => "Delete this style?",
"Стабильность серии" => "Series Consistency",
"🎚 гармонизация цвета: после генерации подтянуть тон и цвет к эталону (детерминированно)" => "🎚 Color matching: align tone and color with the reference after generation",
"сила" => "strength",
"выше = ровнее серия, но сильнее «перекрашивает» сцены с другой палитрой" => "Higher values improve consistency but change scenes with a different palette more",
"🧐 проверка Codex-судьёй: оценка 1–10 по сходству с эталоном, перегенерация с замечаниями" => "🧐 Codex judge: score similarity from 1–10, regenerate with feedback",
"принимать от" => "accept from",
"/ 10, попыток максимум" => "/ 10, maximum attempts",
"Сохранить настройки" => "Save Settings",
"У стиля нет эталонной пары — гармонизация не применяется, судья оценивает только по описанию." => "No reference pair — color matching is disabled; judging uses the description only.",
"Применить к фото" => "Apply to Photos",
"Станет доступно после компиляции стиля." => "Available after the style is compiled.",
"+ {} новых" => "+ {} new",
"Загрузить новые фото…" => "Import New Photos…",
"или выбрать из галереи — все" => "or select from gallery — all",
"применять к оригиналу (v0), а не к текущей версии" => "apply to original (v0) instead of current version",
"Запустить пакет" => "Start Batch",
"Пакет не найден (приложение перезапускалось?)" => "Batch not found (was the app restarted?)",
"← Стиль" => "← Style",
"Пакет «{}»" => "Batch “{}”",
"{done} из {}" => "{done} of {}",
"Отменить пакет" => "Cancel Batch",
"в очереди" => "queued",
"⏳ обработка" => "⏳ processing",
" · {s} с" => " · {s} s",
"⏳ компилируется" => "⏳ compiling",
"готов" => "ready",
"✖ ошибка" => "✖ error",
"новый" => "new",
"Стилей пока нет." => "No styles yet.",
"Новый стиль из описания" => "New Style from Description",
"Название" => "Name",
"Шаги, по одному на строку" => "Steps, one per line",
"Создать и скомпилировать" => "Create and Compile",
"Codex один раз разберёт стиль и выберет режим" => "Codex will analyze the style once and choose a mode",
"Папка Ekphrasis" => "Ekphrasis Folder",
"Сменить…" => "Change…",
"Сохранить" => "Save",
"Окружение" => "Environment",
"Проверить снова" => "Check Again",
"Проверяю…" => "Checking…",
"🧽 Стереть и фон" => "🧽 Erase & Background",
"  isnet.onnx: 40% из 170 МБ" => "  isnet.onnx: 40% of 170 MB",
"Найдено: {}. Выделено: {}. Синие — не выделены; режим «👆 Люди»: клик выделяет или снимает." => "Found: {}. Selected: {}. Blue means unselected; click in People mode to toggle.",
"Ищу людей… (в первый раз скачивается модель, ~170 МБ)" => "Finding people… (first use downloads a model, ~170 MB)",
"Ошибка: {e}" => "Error: {e}",
"Людей не найдено. Закрасьте лишнее кистью." => "No people found. Paint over unwanted areas.",
"Найден один человек; он считается главным и не выделен." => "One person found; kept as the main subject.",
"{} Самый крупный считается главным и оставлен." => "{} The largest person is kept as the main subject.",
"Сначала нажмите «👥 Найти людей»." => "Choose Find People first.",
"Маска пустая: закрасьте кистью или найдите людей." => "Empty mask: paint an area or find people.",
"Готовлю превью…" => "Preparing preview…",
"Маска" => "Mask",
"🖌 Кисть" => "🖌 Brush",
"⌫ Ластик" => "⌫ Eraser",
"👆 Люди" => "👆 People",
"Размер кисти" => "Brush Size",
"👥 Найти людей" => "👥 Find People",
"очистить" => "clear",
" (недоступно: Codex CLI не найден)" => " (unavailable: Codex CLI not found)",
"Чем заполнить" => "Fill Method",
"LaMa — локально, секунды. Хорошо для неба, стен, травы, асфальта." => "LaMa — local, seconds. Good for sky, walls, grass and pavement.",
"Codex — генеративно, 1–3 мин. Для сложного фона: толпа, архитектура, узоры.{codex_note}" => "Codex — generative, 1–3 min. For complex backgrounds: crowds, buildings and patterns.{codex_note}",
"Подсказка для Codex: что должно быть на месте (необязательно)" => "Codex hint: what should replace the area (optional)",
"В обоих случаях меняется только область под маской, остальные пиксели остаются как в оригинале." => "Both methods change only the masked area; all other pixels stay unchanged.",
"Стереть выделенное → v{next}" => "Erase Selection → v{next}",
"Фон" => "Background",
"Удалить, прозрачный PNG" => "Remove, Transparent PNG",
"Заменить цветом" => "Replace with Color",
"Палитра…" => "Color Picker…",
"Размыть, как портретный режим" => "Blur, Portrait Mode",
"Размытие" => "Blur",
"Применить к фону → v{next}" => "Apply Background → v{next}",
"Объект находит локальная модель IS-Net (~170 МБ при первом запуске)." => "Local IS-Net finds the subject (~170 MB download on first use).",
"Стиль {}" => "Style {}",
"Нет версий" => "No versions",
"← Галерея" => "← Gallery",
"версия v{}{}" => "version v{}{}",
" (текущая)" => " (current)",
"⇆ оригинал" => "⇆ original",
"Вписать" => "Fit",
"Продолжить от v{}" => "Continue from v{}",
"✂ Инструменты" => "✂ Tools",
"Удалить фото и все версии?" => "Delete this photo and all versions?",
"Оригинал" => "Original",
" (от v{p})" => " (from v{p})",
"Опишите, что сделать с фото. Codex сам решит: точная правка рецептом (кроп, горизонт, цвет, экспозиция) или генеративная через встроенный image generation." => "Describe your edit. Codex chooses a precise recipe edit (crop, horizon, color, exposure) or image generation.",
"Например: убери провода с неба и сделай закат теплее" => "For example: remove the wires and make the sunset warmer",
"Остановить" => "Stop",
"Редактировать v{} → v{}   ⌘↵" => "Edit v{} → v{}   ⌘↵",
"Название стиля" => "Style Name",
"Сохранить как стиль" => "Save as Style",
"Сохранить цепочку правок v0 → v{} как стиль для пакетной обработки" => "Save edits v0 → v{} as a style for batch processing",
"Применить стиль" => "Apply Style",
"⏳ {} {} с" => "⏳ {} {} s",
"Отмена" => "Cancel",
"Свободно" => "Free",
"Как в оригинале" => "Original Ratio",
"Нет изменений" => "No changes",
"сброс" => "reset",
"Горизонт" => "Straighten",
"Кадр" => "Crop",
"✨ Умный кроп" => "✨ Smart Crop",
"Свет и цвет" => "Light & Color",
"Авто" => "Auto",
"Размер" => "Size",
"Длинная сторона, px (без изменений)" => "Long Edge, px (unchanged)",
"Сбросить всё" => "Reset All",
"Применить → v{next}" => "Apply → v{next}",
"Локально, без Codex. Результат — новая версия в дереве." => "Local, without Codex. Creates a new version in the tree.",
"Качество — число от 1 до 100" => "Quality must be a number from 1 to 100",
"Длинная сторона — число не меньше 16" => "Long edge must be a number of at least 16",
"Сохранено: {}" => "Saved: {}",
"Экспорт" => "Export",
"Экспорт v{shown}" => "Export v{shown}",
"Формат" => "Format",
"Качество" => "Quality",
"Длинная сторона" => "Long Edge",
"как есть" => "unchanged",
"Версия в дереве не меняется." => "The version tree stays unchanged.",
"Показать исходный файл" => "Reveal Source File",
"Сохранить…" => "Save…",
"Экспозиция" => "Exposure",
"Контраст" => "Contrast",
"Света" => "Highlights",
"Тени" => "Shadows",
"Насыщенность" => "Saturation",
"Красочность" => "Vibrance",
"Температура" => "Temperature",
"Оттенок" => "Tint",
"Сочность" => "Vibrance",
"Постер GTA VI" => "GTA VI Poster",
"Студия Ghibli" => "Studio Ghibli",
"JJK · Сибуя" => "JJK · Shibuya",
"Свой запрос" => "Custom prompt",
"Естественное улучшение" => "Natural Enhancement",
"Чёрно-белое" => "Black and White",
"Тёплая плёнка" => "Warm Film",
"Холодный кинематограф" => "Cool Cinema",
"Убрать лишнее с фона" => "Remove Background Clutter",
"Портретный режим" => "Portrait Mode",
"Квадрат для соцсетей" => "Social Square",
_ => s,
}
}
#[macro_export]
macro_rules! trf {
    ($ru:literal, $en:literal $(,)?) => { if $crate::i18n::language() == $crate::i18n::Language::Russian { format!($ru) } else { format!($en) } };
    ($ru:literal, $en:literal, $($args:tt)*) => { if $crate::i18n::language() == $crate::i18n::Language::Russian { format!($ru, $($args)*) } else { format!($en, $($args)*) } };
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_first_preferred_language() {
        assert_eq!(select(&["ru-RU".into(), "en".into()]), Language::Russian);
        assert_eq!(select(&["en-GB".into(), "ru".into()]), Language::English);
        assert_eq!(select(&["fr".into()]), Language::English);
        assert_eq!(select(&[]), Language::English);
        assert_eq!(select(&["ru.UTF-8".into()]), Language::Russian);
        assert_eq!(select(&["ru_RU.UTF-8".into()]), Language::Russian);
    }
    #[test]
    fn translates_ui_but_preserves_user_text() {
        assert_eq!(translate(Language::English, "Галерея"), "Gallery");
        assert_eq!(translate(Language::Russian, "Галерея"), "Галерея");
        assert_eq!(
            translate(Language::English, "Мой новый стиль"),
            "Мой новый стиль"
        );
        assert_eq!(translate(Language::English, "Экспозиция"), "Exposure");
    }
}
