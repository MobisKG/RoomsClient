//! Everything people read in the window and the tray menu, in ru, ky and en.

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    Ru,
    Ky,
    En,
}

pub fn lang() -> Lang {
    let l = sys_locale::get_locale().unwrap_or_default().to_lowercase();
    if l.starts_with("ky") {
        Lang::Ky
    } else if l.starts_with("en") {
        Lang::En
    } else {
        Lang::Ru
    }
}

pub fn t(lang: Lang, key: &str) -> &'static str {
    let (ru, ky, en) = match key {
        "title" => ("Сканер документов", "Документ сканери", "Document scanner"),
        "scan_qr" => (
            "Откройте приложение Rooms на телефоне: Меню › Сканировать QR-код, и наведите камеру на код.",
            "Телефондогу Rooms тиркемесин ачыңыз: Меню › QR-кодду скандоо, жана камераны кодго багыттаңыз.",
            "Open the Rooms app on your phone: Menu › Scan a QR code, and point the camera at the code.",
        ),
        "joins" => (
            "Сканер привяжется к объекту, в котором вы сейчас работаете в приложении.",
            "Сканер тиркемеде азыр иштеп жаткан объектиңизге туташат.",
            "The scanner joins the property you are working in on the phone.",
        ),
        "code" => ("Код", "Код", "Code"),
        "starting" => ("Подключение…", "Туташуу…", "Connecting…"),
        "no_server" => (
            "Нет связи с сервером Rooms. Повторим через несколько секунд.",
            "Rooms серверине байланыш жок. Бир нече секунддан кийин кайталайбыз.",
            "Cannot reach the Rooms server. Retrying in a few seconds.",
        ),
        "property" => ("Объект", "Объект", "Property"),
        "device" => ("Компьютер", "Компьютер", "Computer"),
        "server" => (
            "Связь с сервером",
            "Сервер менен байланыш",
            "Server connection",
        ),
        "online" => ("в сети", "тармакта", "online"),
        "connecting" => ("подключается…", "туташууда…", "connecting…"),
        "offline" => ("нет связи", "байланыш жок", "offline"),
        "devices" => ("Устройства", "Түзмөктөр", "Devices"),
        "no_devices" => (
            "Устройств пока нет. Подключите сканер или другое устройство кабелем USB.",
            "Азырынча түзмөк жок. Сканерди же башка түзмөктү USB кабели менен туташтырыңыз.",
            "No devices yet. Plug in the scanner or another device by USB.",
        ),
        "st_disconnected" => ("отключено", "өчүк", "disconnected"),
        "st_needs_driver" => ("нужен драйвер", "драйвер керек", "driver needed"),
        "st_error" => ("ошибка", "ката", "error"),
        "st_checking" => ("проверяется…", "текшерилүүдө…", "checking…"),
        "st_ready" => ("готов к работе", "иштөөгө даяр", "ready"),
        "st_busy" => (
            "занят другой программой",
            "башка программа ээлеп турат",
            "in use by another program",
        ),
        "busy_with" => (
            "Сканер занят программой «{app}». Закройте её, в том числе значок у часов, и сканер заработает.",
            "Сканерди «{app}» программасы ээлеп турат. Аны, сааттын жанындагы белгисин да жабыңыз, ошондо сканер иштейт.",
            "The scanner is in use by {app}. Close it, including its icon by the clock, and the scanner will work.",
        ),
        "st_found" => (
            "найдено, не подключено",
            "табылды, туташкан эмес",
            "found, not added",
        ),
        "pair_device" => ("Подключить", "Туташтыруу", "Add"),
        "forget" => ("Забыть", "Унутуу", "Forget"),
        "forget_ask" => (
            "Забыть устройство? Его придётся подключить заново.",
            "Түзмөктү унутасызбы? Аны кайра туташтыруу керек болот.",
            "Forget the device? It will have to be added again.",
        ),
        "download_driver" => ("Скачать драйвер", "Драйверди жүктөө", "Download driver"),
        "no_driver_link" => (
            "За драйвером для этой системы обратитесь в поддержку Rooms.",
            "Бул система үчүн драйвер боюнча Rooms колдоо кызматына кайрылыңыз.",
            "For a driver for this system, contact Rooms support.",
        ),
        "kind_document_scanner" => ("Сканер документов", "Документ сканери", "Document scanner"),
        "kind_key_encoder" => ("Выдача ключей", "Ачкыч берүү", "Key encoder"),
        "kind_camera" => ("Камера", "Камера", "Camera"),
        "queue" => ("Ждут отправки", "Жөнөтүүнү күтүүдө", "Waiting to upload"),
        "revoked" => (
            "Сканер отвязан от объекта. Привяжите его заново.",
            "Сканер объекттен ажыратылды. Кайра туташтырыңыз.",
            "The scanner was removed from the property. Pair it again.",
        ),
        "pair_again" => ("Привязать заново", "Кайра туташтыруу", "Pair again"),
        "sign_out" => ("Выйти", "Чыгуу", "Sign out"),
        "sign_out_ask" => (
            "Отвязать сканер от объекта? Кнопка «Скан» в кабинете пропадёт, пока его не привяжут снова.",
            "Сканерди объекттен ажыратасызбы? Кабинеттеги «Скан» баскычы кайра туташмайынча жоголот.",
            "Remove the scanner from the property? The Scan button in the cabinet disappears until it is paired again.",
        ),
        "yes" => ("Выйти", "Чыгуу", "Sign out"),
        "cancel" => ("Отмена", "Жокко чыгаруу", "Cancel"),
        "signing_out" => ("Выход…", "Чыгуу…", "Signing out…"),
        "open" => ("Открыть", "Ачуу", "Open"),
        "quit" => ("Закрыть программу", "Программаны жабуу", "Quit"),
        "hidden" => (
            "Окно можно закрыть: программа продолжит работать в фоне, значок — возле часов.",
            "Терезени жабууга болот: программа фондо иштей берет, белгиси сааттын жанында.",
            "You can close the window: the app keeps working in the background, icon next to the clock.",
        ),
        "update_downloading" => (
            "Скачивается обновление",
            "Жаңыртуу жүктөлүүдө",
            "Downloading update",
        ),
        "update_ready" => (
            "Обновление готово к установке",
            "Жаңыртуу орнотууга даяр",
            "Update ready to install",
        ),
        "update_restart" => ("Перезапустить", "Кайра иштетүү", "Restart"),
        "update_failed" => (
            "Не удалось скачать обновление, попробуем позже",
            "Жаңыртууну жүктөө ишке ашкан жок, кийинчерээк аракет кылабыз",
            "Could not download the update, will try again later",
        ),
        _ => ("", "", ""),
    };
    match lang {
        Lang::Ru => ru,
        Lang::Ky => ky,
        Lang::En => en,
    }
}
