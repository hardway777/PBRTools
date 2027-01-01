//! Interface translations (Russian / English).
//!
//! Static Slint texts live in the `Tr` global; `apply_window_texts` fills
//! it from the dictionary below. Dynamic strings built in Rust go through
//! `t()` / `tf()` while the UI thread language is set with `set_lang()`.

use std::cell::Cell;

use slint::ComponentHandle;

use crate::{MainWindow, Tr};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

impl From<pbr_app::Language> for Lang {
    fn from(l: pbr_app::Language) -> Self {
        match l {
            pbr_app::Language::Ru => Lang::Ru,
            pbr_app::Language::En => Lang::En,
        }
    }
}

thread_local! {
    static LANG: Cell<Lang> = const { Cell::new(Lang::Ru) };
}

pub fn set_lang(lang: Lang) {
    LANG.with(|c| c.set(lang));
}

pub fn lang() -> Lang {
    LANG.with(|c| c.get())
}

/// English text for a Russian source string, if known.
fn en(ru: &str) -> Option<&'static str> {
    Some(match ru {
        " · авто-инверсия" => " · auto-invert",
        " · готово: {}" => " · done: {}",
        ", не размещено: {}" => ", not placed: {}",
        ", не размещено: {} (нет подходящего канала в пресете)" => ", not placed: {} (no matching channel in preset)",
        ", с ошибкой: {}" => ", failed: {}",
        "8- и 16-битные PNG/TGA/TIFF (16 бит предпочтительнее — меньше ступенек на градиентах). Перетаскивание добавляет файлы в список, дубликаты игнорируются." => "8- and 16-bit PNG/TGA/TIFF (16-bit preferred — fewer steps on gradients). Drag and drop adds files to the list, duplicates are ignored.",
        "DirectX (Y вниз)" => "DirectX (Y down)",
        "OpenGL (Y вверх)" => "OpenGL (Y up)",
        "PBR Tools — работа с текстурами" => "PBR Tools — texture workbench",
        "{name} — карта нормалей" => "{name} — normal map",
        "{name} — предпросмотр" => "{name} — preview",
        "Альфа" => "Alpha",
        "Базовый цвет" => "Base color",
        "Все файлы уже в списке" => "All files are already in the list",
        "Встроенный пресет удалить нельзя" => "A built-in preset cannot be deleted",
        "Выбрать папку…" => "Choose folder…",
        "Выкл" => "Off",
        "Высота" => "Height",
        "Высоту в альфа-канал" => "Height to alpha channel",
        "Генерация…" => "Generating…",
        "Глянец" => "Glossiness",
        "Готовится предпросмотр…" => "Preparing preview…",
        "Готово: {path}" => "Done: {path}",
        "Готово: {}, с ошибкой: {} → {}" => "Done: {}, failed: {} → {}",
        "Готово: файлов {} → {}" => "Done: {} file(s) → {}",
        "Добавить файлы…" => "Add files…",
        "Добавлено файлов: {}" => "Files added: {}",
        "Добавлено файлов: {}, дубликатов пропущено: {}" => "Files added: {}, duplicates skipped: {}",
        "Добавьте карты высоты кнопкой сверху, перетащите их в окно или на список — здесь появятся эскизы. Каждая карта превратится в <имя>_Normal.png." => "Add height maps with the button above or drag them into the window or the list — thumbnails will appear here. Each map becomes <name>_Normal.png.",
        "Загрузка…" => "Loading…",
        "Закрыть" => "Close",
        "Затенение (AO)" => "Ambient occlusion (AO)",
        "Зелёный" => "Green",
        "Идёт генерация…" => "Generating…",
        "Идёт обработка: {} из {}" => "Processing: {} of {}",
        "Изменения параметров применяются сразу; чтобы сохранить их в пресете, задайте имя и нажмите «Сохранить» (встроенный пресет защищён)." => "Changes are applied immediately; to keep them in a preset, enter a name and press \"Save\" (built-in presets are protected).",
        "Имя нового пресета" => "New preset name",
        "Имя пресета" => "Preset name",
        "Инверсия" => "Invert",
        "Инверсия высоты" => "Invert height",
        "Источник" => "Source",
        "Исходник" => "Source",
        "Канал не задан" => "Channel not set",
        "Каналы" => "Channels",
        "Карта высоты" => "Height map",
        "Карта высоты ещё не выбрана" => "No height map selected yet",
        "Карта высоты не выбрана" => "No height map selected",
        "Карта нормалей" => "Normal map",
        "Карта нормалей из карты высоты" => "Normal map from height map",
        "Константа 0.0" => "Constant 0.0",
        "Константа 1.0" => "Constant 1.0",
        "Константа {:.1}" => "Constant {:.1}",
        "Красный" => "Red",
        "Куда сохранять" => "Save to",
        "Металлик" => "Metallic",
        "Метод" => "Method",
        "Мой рок" => "My rock",
        "Мой рок 2" => "My rock 2",
        "Мягкий рельеф" => "Soft relief",
        "Настройки" => "Settings",
        "Не распознано" => "Not recognized",
        "Не удалось сохранить настройки: {e}" => "Failed to save settings: {e}",
        "Нормали" => "Normals",
        "Нормализация яркости" => "Normalize brightness",
        "Обработка: 0 из {total}" => "Processing: 0 of {total}",
        "Обработка: {} из {total}" => "Processing: {} of {total}",
        "Открыть" => "Open",
        "Открыть папку" => "Open folder",
        "Очистить список" => "Clear list",
        "Ошибка: {e}" => "Error: {e}",
        "Ошибка: поток генерации завершился" => "Error: generation thread stopped",
        "Папка вывода" => "Output folder",
        "Папка вывода изменена" => "Output folder changed",
        "Папка настроек" => "Settings folder",
        "Переименовать" => "Rename",
        "Подходящих изображений в перетаскивании нет" => "No suitable images in the drop",
        "Порог границ" => "Edge threshold",
        "После обработки" => "After processing",
        "Предпросмотр" => "Preview",
        "Пресет" => "Preset",
        "Пресет «{name}» сохранён" => "Preset \"{name}\" saved",
        "Пресет переименован в «{name}»" => "Preset renamed to \"{name}\"",
        "Пресет удалён" => "Preset deleted",
        "Пресеты нормалей" => "Normal map presets",
        "Прозрачность" => "Opacity",
        "Пусто" => "Empty",
        "Размер свёртки" => "Kernel size",
        "Размещено файлов: {}" => "Files placed: {}",
        "Распаковано файлов: {} → {}" => "Files unpacked: {} → {}",
        "Распаковать текстуру" => "Unpack texture",
        "Результат" => "Result",
        "Результат сохраняется рядом с первой текстурой" => "Result is saved next to the first texture",
        "Результат: " => "Result: ",
        "Результат: —" => "Result: —",
        "Роль текстуры" => "Texture role",
        "Русский" => "Русский",
        "Рядом с первой текстурой" => "Next to the first texture",
        "Рядом с первой текстурой ({})" => "Next to the first texture ({})",
        "Рядом с текстурой" => "Next to texture",
        "Сгенерировать карту нормалей" => "Generate normal map",
        "Сгенерировать карты нормалей" => "Generate normal maps",
        "Сглаживание" => "Smoothing",
        "Сила" => "Strength",
        "Сила сглаживания" => "Smoothing strength",
        "Синий" => "Blue",
        "Скомбинировать" => "Combine",
        "Сначала добавьте карты высоты" => "Add height maps first",
        "Сохранить" => "Save",
        "Сохранить как пресет" => "Save as preset",
        "Спекуляр" => "Specular",
        "Стандарт" => "Standard",
        "Текстура" => "Texture",
        "Текстура не выбрана" => "No texture selected",
        "Текстуры" => "Textures",
        "Удалить" => "Delete",
        "Умное сглаживание (дезеринг)" => "Smart smoothing (de-banding)",
        "Файл назначен, роль не распознана — используется как есть" => "File assigned, role not recognized — used as is",
        "Файлов в списке: {}" => "Files in list: {}",
        "Формат нормалей" => "Normal format",
        "Центральные разности" => "Central differences",
        "Что взять из текстуры" => "Take from texture",
        "Чёткие грани" => "Sharp edges",
        "Шероховатость" => "Roughness",
        "Эмиссия" => "Emission",
        "Язык интерфейса" => "Interface language",
        "Яркость" => "Luminance",
        "встроенный пресет переименовать нельзя" => "a built-in preset cannot be renamed",
        "или перетащите файл" => "or drop a file",
        "или перетащите файлы" => "or drop files",
        "имя пресета пустое" => "preset name is empty",
        "обработка" => "processing",
        "предел" => "limit",
        "распознано: {} · {:.0}%" => "recognized: {} · {:.0}%",
        "роль не распознана" => "role not recognized",
        "сглаживает плавные участки, не переходя через резкие перепады" => "smooths gentle areas without crossing sharp edges",
        "убирает ступеньки на плавных градиентах, сохраняя чёткие грани" => "removes steps on smooth gradients while keeping sharp edges",
        "универсальная программа для работы с текстурами" => "universal texture workbench",
        _ => return None,
    })
}

/// Translate a UI string into the current language.
pub fn t(ru: &str) -> String {
    match lang() {
        Lang::Ru => ru.to_string(),
        Lang::En => en(ru).map(str::to_string).unwrap_or_else(|| ru.to_string()),
    }
}

/// Translate a template (with `{}` / `{name}` / `{:.1}` placeholders) and
/// substitute the arguments in order.
pub fn tf(ru_template: &str, args: &[String]) -> String {
    let tpl = t(ru_template);
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut chars = tpl.chars().peekable();
    let mut idx = 0usize;
    while let Some(c) = chars.next() {
        if c == '{' {
            let mut spec = String::new();
            while let Some(&n) = chars.peek() {
                chars.next();
                if n == '}' {
                    break;
                }
                spec.push(n);
            }
            if let Some(a) = args.get(idx) {
                out.push_str(a);
                idx += 1;
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Push every static Slint string into the `Tr` global for `lang`.
pub fn apply_window_texts(ui: &MainWindow, lang: Lang) {
    let tr = ui.global::<Tr>();
    let en = lang == Lang::En;
    tr.set_s0(if en { "8- and 16-bit PNG/TGA/TIFF (16-bit preferred — fewer steps on gradients). Drag and drop adds files to the list, duplicates are ignored." } else { "8- и 16-битные PNG/TGA/TIFF (16 бит предпочтительнее — меньше ступенек на градиентах). Перетаскивание добавляет файлы в список, дубликаты игнорируются." }.into());
    tr.set_s1(if en { "PBR Tools — texture workbench" } else { "PBR Tools — работа с текстурами" }.into());
    tr.set_s2(if en { "Choose folder…" } else { "Выбрать папку…" }.into());
    tr.set_s3(if en { "Height to alpha channel" } else { "Высоту в альфа-канал" }.into());
    tr.set_s4(if en { "Generating…" } else { "Генерация…" }.into());
    tr.set_s5(if en { "Add files…" } else { "Добавить файлы…" }.into());
    tr.set_s6(if en { "Add height maps with the button above or drag them into the window or the list — thumbnails will appear here. Each map becomes <name>_Normal.png." } else { "Добавьте карты высоты кнопкой сверху, перетащите их в окно или на список — здесь появятся эскизы. Каждая карта превратится в <имя>_Normal.png." }.into());
    tr.set_s7(if en { "Loading…" } else { "Загрузка…" }.into());
    tr.set_s8(if en { "Close" } else { "Закрыть" }.into());
    tr.set_s9(if en { "Generating…" } else { "Идёт генерация…" }.into());
    tr.set_s10(if en { "Changes are applied immediately; to keep them in a preset, enter a name and press \"Save\" (built-in presets are protected)." } else { "Изменения параметров применяются сразу; чтобы сохранить их в пресете, задайте имя и нажмите «Сохранить» (встроенный пресет защищён)." }.into());
    tr.set_s11(if en { "New preset name" } else { "Имя нового пресета" }.into());
    tr.set_s12(if en { "Preset name" } else { "Имя пресета" }.into());
    tr.set_s13(if en { "Invert" } else { "Инверсия" }.into());
    tr.set_s14(if en { "Invert height" } else { "Инверсия высоты" }.into());
    tr.set_s15(if en { "Source" } else { "Источник" }.into());
    tr.set_s16(if en { "Channels" } else { "Каналы" }.into());
    tr.set_s17(if en { "No height map selected" } else { "Карта высоты не выбрана" }.into());
    tr.set_s18(if en { "Normal map" } else { "Карта нормалей" }.into());
    tr.set_s19(if en { "Normal map from height map" } else { "Карта нормалей из карты высоты" }.into());
    tr.set_s20(if en { "Save to" } else { "Куда сохранять" }.into());
    tr.set_s21(if en { "Method" } else { "Метод" }.into());
    tr.set_s22(if en { "Settings" } else { "Настройки" }.into());
    tr.set_s23(if en { "Normalize brightness" } else { "Нормализация яркости" }.into());
    tr.set_s24(if en { "Open" } else { "Открыть" }.into());
    tr.set_s25(if en { "Open folder" } else { "Открыть папку" }.into());
    tr.set_s26(if en { "Clear list" } else { "Очистить список" }.into());
    tr.set_s27(if en { "Output folder" } else { "Папка вывода" }.into());
    tr.set_s28(if en { "Settings folder" } else { "Папка настроек" }.into());
    tr.set_s29(if en { "Rename" } else { "Переименовать" }.into());
    tr.set_s30(if en { "Edge threshold" } else { "Порог границ" }.into());
    tr.set_s31(if en { "Preview" } else { "Предпросмотр" }.into());
    tr.set_s32(if en { "Preset" } else { "Пресет" }.into());
    tr.set_s33(if en { "Normal map presets" } else { "Пресеты нормалей" }.into());
    tr.set_s34(if en { "Kernel size" } else { "Размер свёртки" }.into());
    tr.set_s35(if en { "Unpack texture" } else { "Распаковать текстуру" }.into());
    tr.set_s36(if en { "Result: " } else { "Результат: " }.into());
    tr.set_s37(if en { "Result: —" } else { "Результат: —" }.into());
    tr.set_s38(if en { "Texture role" } else { "Роль текстуры" }.into());
    tr.set_s39(if en { "Русский" } else { "Русский" }.into());
    tr.set_s40(if en { "Next to texture" } else { "Рядом с текстурой" }.into());
    tr.set_s41(if en { "Generate normal map" } else { "Сгенерировать карту нормалей" }.into());
    tr.set_s42(if en { "Generate normal maps" } else { "Сгенерировать карты нормалей" }.into());
    tr.set_s43(if en { "Smoothing" } else { "Сглаживание" }.into());
    tr.set_s44(if en { "Strength" } else { "Сила" }.into());
    tr.set_s45(if en { "Smoothing strength" } else { "Сила сглаживания" }.into());
    tr.set_s46(if en { "Combine" } else { "Скомбинировать" }.into());
    tr.set_s47(if en { "Save" } else { "Сохранить" }.into());
    tr.set_s48(if en { "Save as preset" } else { "Сохранить как пресет" }.into());
    tr.set_s49(if en { "Delete" } else { "Удалить" }.into());
    tr.set_s50(if en { "Smart smoothing (de-banding)" } else { "Умное сглаживание (дезеринг)" }.into());
    tr.set_s51(if en { "Normal format" } else { "Формат нормалей" }.into());
    tr.set_s52(if en { "Take from texture" } else { "Что взять из текстуры" }.into());
    tr.set_s53(if en { "Interface language" } else { "Язык интерфейса" }.into());
    tr.set_s54(if en { "or drop a file" } else { "или перетащите файл" }.into());
    tr.set_s55(if en { "or drop files" } else { "или перетащите файлы" }.into());
    tr.set_s56(if en { "processing" } else { "обработка" }.into());
    tr.set_s57(if en { "limit" } else { "предел" }.into());
    tr.set_s58(if en { "role not recognized" } else { "роль не распознана" }.into());
    tr.set_s59(if en { "smooths gentle areas without crossing sharp edges" } else { "сглаживает плавные участки, не переходя через резкие перепады" }.into());
    tr.set_s60(if en { "removes steps on smooth gradients while keeping sharp edges" } else { "убирает ступеньки на плавных градиентах, сохраняя чёткие грани" }.into());
    tr.set_s61(if en { "universal texture workbench" } else { "универсальная программа для работы с текстурами" }.into());
}
