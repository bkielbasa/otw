"""OTW's own names of keys, by language, for GetKeyNameText (#693, #701).

scripts/gen-kbdtables.py writes these into kbdlayout/tables.rs. They are
OTW's own wording, written for OTW from common keyboard labelling in each
language (the words printed on keys and used in manuals); they are not
taken from Windows' layouts. The .klc files the generator reads give only
the mappings (keys, characters, dead keys, the keypad's decimal key);
their KEYNAME, KEYNAME_EXT and KEYNAME_DEAD sections are not used.

Each language has
* `plain`: keys by set 1 scan code; "{decimal}" in the keypad's decimal
  key's name is what the layout's key types ('.' or ',');
* `ext`: extended keys (E0 prefix) by scan code; 0x38 is `altgr` in a
  layout whose right Alt is AltGr;
* `dead`: dead keys by their accent. Every dead key of a layout that uses
  the language must have a name here (the generator stops otherwise).

`LAYOUTS` says which language names each layout's keys and which its dead
keys. Which language a layout uses follows Windows' choice for that
layout (English for US, UK, US-International, Czech, Hungarian, Polish
and Russian; the dead key of Polish (Programmers) in Polish); the words
are OTW's.
"""

# Keys every language names alike.
_FUNCTION = {0x3B + i: f"F{i + 1}" for i in range(10)}
_FUNCTION.update({0x57: "F11", 0x58: "F12"})
_FUNCTION.update({0x7C + i: f"F{i + 13}" for i in range(12)})


def _keypad(prefix):
    """The keypad's keys (not extended) with `prefix` ("Keypad")."""
    names = {0x37: f"{prefix} *", 0x4A: f"{prefix} -", 0x4E: f"{prefix} +", 0x53: prefix + " {decimal}"}
    for scan, digit in zip([0x47, 0x48, 0x49, 0x4B, 0x4C, 0x4D, 0x4F, 0x50, 0x51, 0x52], "7894561230"):
        names[scan] = f"{prefix} {digit}"
    return names


def _language(prefix, plain, ext, altgr, dead):
    out = dict(_FUNCTION)
    out.update(_keypad(prefix))
    out.update(plain)
    return {"plain": out, "ext": ext, "altgr": altgr, "dead": dead}


LANGUAGES = {
    "en": _language(
        "Keypad",
        {0x01: "Esc", 0x0E: "Backspace", 0x0F: "Tab", 0x1C: "Enter", 0x1D: "Ctrl", 0x2A: "Shift", 0x36: "Right Shift",
         0x38: "Alt", 0x39: "Space", 0x3A: "Caps Lock", 0x45: "Pause", 0x46: "Scroll Lock", 0x54: "SysRq"},
        {0x1C: "Keypad Enter", 0x1D: "Right Ctrl", 0x35: "Keypad /", 0x37: "Print Screen", 0x38: "Right Alt",
         0x45: "Num Lock", 0x46: "Break", 0x47: "Home", 0x48: "Up Arrow", 0x49: "Page Up", 0x4B: "Left Arrow",
         0x4D: "Right Arrow", 0x4F: "End", 0x50: "Down Arrow", 0x51: "Page Down", 0x52: "Insert", 0x53: "Delete",
         0x56: "Help", 0x5B: "Left Windows", 0x5C: "Right Windows", 0x5D: "Menu"},
        "AltGr",
        {"´": "Acute accent", "`": "Grave accent", "^": "Circumflex accent", "¨": "Diaeresis", "~": "Tilde",
         "ˇ": "Caron", "˝": "Double acute accent", "°": "Ring above", "˛": "Ogonek", "˘": "Breve", "¸": "Cedilla",
         "˙": "Dot above", "·": "Middle dot", "'": "Apostrophe accent", '"': "Quotation mark accent"},
    ),
    "de": _language(
        "Ziffernblock",
        {0x01: "Esc", 0x0E: "Rücktaste", 0x0F: "Tab", 0x1C: "Eingabe", 0x1D: "Strg", 0x2A: "Umschalt",
         0x36: "Umschalt rechts", 0x38: "Alt", 0x39: "Leertaste", 0x3A: "Feststelltaste", 0x45: "Pause",
         0x46: "Rollen", 0x54: "S-Abf"},
        {0x1C: "Ziffernblock Eingabe", 0x1D: "Strg rechts", 0x35: "Ziffernblock /", 0x37: "Druck", 0x38: "Alt rechts",
         0x45: "Num Lock", 0x46: "Unterbrechen", 0x47: "Pos1", 0x48: "Pfeil oben", 0x49: "Bild auf",
         0x4B: "Pfeil links", 0x4D: "Pfeil rechts", 0x4F: "Ende", 0x50: "Pfeil unten", 0x51: "Bild ab",
         0x52: "Einfg", 0x53: "Entf", 0x56: "Hilfe", 0x5B: "Windows links", 0x5C: "Windows rechts", 0x5D: "Menü"},
        "Alt Gr",
        {"´": "Akut-Akzent", "`": "Gravis-Akzent", "^": "Zirkumflex-Akzent", "¨": "Trema", "~": "Tilde"},
    ),
    "fr": _language(
        "Pavé numérique",
        {0x01: "Échap", 0x0E: "Retour arrière", 0x0F: "Tab", 0x1C: "Entrée", 0x1D: "Ctrl", 0x2A: "Maj",
         0x36: "Maj droite", 0x38: "Alt", 0x39: "Espace", 0x3A: "Verr Maj", 0x45: "Pause", 0x46: "Arrêt défil",
         0x54: "Syst"},
        {0x1C: "Pavé numérique Entrée", 0x1D: "Ctrl droite", 0x35: "Pavé numérique /", 0x37: "Impr écran",
         0x38: "Alt droite", 0x45: "Verr Num", 0x46: "Interruption", 0x47: "Début", 0x48: "Flèche haut",
         0x49: "Page préc.", 0x4B: "Flèche gauche", 0x4D: "Flèche droite", 0x4F: "Fin", 0x50: "Flèche bas",
         0x51: "Page suiv.", 0x52: "Inser", 0x53: "Suppr", 0x56: "Aide", 0x5B: "Windows gauche",
         0x5C: "Windows droite", 0x5D: "Menu"},
        "Alt Gr",
        {"´": "Accent aigu", "`": "Accent grave", "^": "Accent circonflexe", "¨": "Tréma", "~": "Tilde"},
    ),
    "es": _language(
        "Teclado numérico",
        {0x01: "Esc", 0x0E: "Retroceso", 0x0F: "Tabulador", 0x1C: "Intro", 0x1D: "Ctrl", 0x2A: "Mayús",
         0x36: "Mayús derecha", 0x38: "Alt", 0x39: "Espacio", 0x3A: "Bloq Mayús", 0x45: "Pausa", 0x46: "Bloq Despl",
         0x54: "Pet Sis"},
        {0x1C: "Teclado numérico Intro", 0x1D: "Ctrl derecha", 0x35: "Teclado numérico /", 0x37: "Impr Pant",
         0x38: "Alt derecha", 0x45: "Bloq Núm", 0x46: "Inter", 0x47: "Inicio", 0x48: "Cursor arriba",
         0x49: "Re Pág", 0x4B: "Cursor izquierda", 0x4D: "Cursor derecha", 0x4F: "Fin", 0x50: "Cursor abajo",
         0x51: "Av Pág", 0x52: "Insertar", 0x53: "Supr", 0x56: "Ayuda", 0x5B: "Windows izquierda",
         0x5C: "Windows derecha", 0x5D: "Menú"},
        "Alt Gr",
        {"´": "Acento agudo", "`": "Acento grave", "^": "Acento circunflejo", "¨": "Diéresis", "~": "Tilde"},
    ),
    "it": _language(
        "Tastierino",
        {0x01: "Esc", 0x0E: "Indietro", 0x0F: "Tab", 0x1C: "Invio", 0x1D: "Ctrl", 0x2A: "Maiusc",
         0x36: "Maiusc destro", 0x38: "Alt", 0x39: "Spazio", 0x3A: "Bloc Maiusc", 0x45: "Pausa", 0x46: "Bloc Scorr",
         0x54: "R Sist"},
        {0x1C: "Tastierino Invio", 0x1D: "Ctrl destro", 0x35: "Tastierino /", 0x37: "Stamp", 0x38: "Alt destro",
         0x45: "Bloc Num", 0x46: "Interr", 0x47: "Inizio", 0x48: "Cursore su", 0x49: "Pag su",
         0x4B: "Cursore sinistra", 0x4D: "Cursore destra", 0x4F: "Fine", 0x50: "Cursore giù", 0x51: "Pag giù",
         0x52: "Ins", 0x53: "Canc", 0x56: "Guida", 0x5B: "Windows sinistro", 0x5C: "Windows destro", 0x5D: "Menu"},
        "Alt Gr",
        {"´": "Accento acuto", "`": "Accento grave", "^": "Accento circonflesso", "¨": "Dieresi", "~": "Tilde"},
    ),
    "da": _language(
        "Taltastatur",
        {0x01: "Esc", 0x0E: "Slet tilbage", 0x0F: "Tab", 0x1C: "Enter", 0x1D: "Ctrl", 0x2A: "Skift",
         0x36: "Skift højre", 0x38: "Alt", 0x39: "Mellemrumstast", 0x3A: "Caps Lock", 0x45: "Pause",
         0x46: "Scroll Lock", 0x54: "SysRq"},
        {0x1C: "Taltastatur Enter", 0x1D: "Ctrl højre", 0x35: "Taltastatur /", 0x37: "Print Screen",
         0x38: "Alt højre", 0x45: "Num Lock", 0x46: "Break", 0x47: "Home", 0x48: "Pil opad", 0x49: "Page Up",
         0x4B: "Pil mod venstre", 0x4D: "Pil mod højre", 0x4F: "End", 0x50: "Pil nedad", 0x51: "Page Down",
         0x52: "Insert", 0x53: "Delete", 0x56: "Hjælp", 0x5B: "Windows venstre", 0x5C: "Windows højre",
         0x5D: "Menu"},
        "Alt Gr",
        {"´": "Akut accent", "`": "Grav accent", "^": "Cirkumfleks", "¨": "Omlyd", "~": "Tilde"},
    ),
    "no": _language(
        "Talltastatur",
        {0x01: "Esc", 0x0E: "Rettetast", 0x0F: "Tab", 0x1C: "Enter", 0x1D: "Ctrl", 0x2A: "Skift",
         0x36: "Skift høyre", 0x38: "Alt", 0x39: "Mellomromstast", 0x3A: "Caps Lock", 0x45: "Pause",
         0x46: "Scroll Lock", 0x54: "SysRq"},
        {0x1C: "Talltastatur Enter", 0x1D: "Ctrl høyre", 0x35: "Talltastatur /", 0x37: "Print Screen",
         0x38: "Alt høyre", 0x45: "Num Lock", 0x46: "Break", 0x47: "Home", 0x48: "Pil oppover", 0x49: "Page Up",
         0x4B: "Pil mot venstre", 0x4D: "Pil mot høyre", 0x4F: "End", 0x50: "Pil nedover", 0x51: "Page Down",
         0x52: "Insert", 0x53: "Delete", 0x56: "Hjelp", 0x5B: "Windows venstre", 0x5C: "Windows høyre",
         0x5D: "Meny"},
        "Alt Gr",
        {"´": "Akutt", "`": "Grav aksent", "^": "Sirkumfleks", "¨": "Trema", "~": "Tilde"},
    ),
    "sv": _language(
        "Numerisk",
        {0x01: "Esc", 0x0E: "Backstegstangent", 0x0F: "Tab", 0x1C: "Enter", 0x1D: "Ctrl", 0x2A: "Skift",
         0x36: "Skift höger", 0x38: "Alt", 0x39: "Mellanslag", 0x3A: "Caps Lock", 0x45: "Pause",
         0x46: "Scroll Lock", 0x54: "SysRq"},
        {0x1C: "Numerisk Enter", 0x1D: "Ctrl höger", 0x35: "Numerisk /", 0x37: "Print Screen", 0x38: "Alt höger",
         0x45: "Num Lock", 0x46: "Break", 0x47: "Home", 0x48: "Pil upp", 0x49: "Page Up", 0x4B: "Pil vänster",
         0x4D: "Pil höger", 0x4F: "End", 0x50: "Pil ned", 0x51: "Page Down", 0x52: "Insert", 0x53: "Delete",
         0x56: "Hjälp", 0x5B: "Windows vänster", 0x5C: "Windows höger", 0x5D: "Meny"},
        "Alt Gr",
        {"´": "Akut accent", "`": "Grav accent", "^": "Cirkumflex", "¨": "Trema", "~": "Tilde"},
    ),
    "fi": _language(
        "Numeronäppäimistö",
        {0x01: "Esc", 0x0E: "Askelpalautin", 0x0F: "Sarkain", 0x1C: "Enter", 0x1D: "Ctrl", 0x2A: "Vaihto",
         0x36: "Vaihto oikea", 0x38: "Alt", 0x39: "Välilyönti", 0x3A: "Caps Lock", 0x45: "Pause",
         0x46: "Scroll Lock", 0x54: "SysRq"},
        {0x1C: "Numeronäppäimistö Enter", 0x1D: "Ctrl oikea", 0x35: "Numeronäppäimistö /", 0x37: "Print Screen",
         0x38: "Alt oikea", 0x45: "Num Lock", 0x46: "Break", 0x47: "Home", 0x48: "Nuoli ylös", 0x49: "Page Up",
         0x4B: "Nuoli vasemmalle", 0x4D: "Nuoli oikealle", 0x4F: "End", 0x50: "Nuoli alas", 0x51: "Page Down",
         0x52: "Insert", 0x53: "Delete", 0x56: "Ohje", 0x5B: "Windows vasen", 0x5C: "Windows oikea",
         0x5D: "Valikko"},
        "Alt Gr",
        {"´": "Akuutti", "`": "Gravis", "^": "Sirkumfleksi", "¨": "Treema", "~": "Tilde"},
    ),
    # (Only dead keys: Polish layouts name their keys in English.)
    "pl": {"dead": {"~": "Tylda"}},
}

# Each layout (DLL): the language of its keys' names and of its dead keys'.
LAYOUTS = {
    "kbdus": ("en", "en"),
    "kbduk": ("en", "en"),
    "kbdgr": ("de", "de"),
    "kbdfr": ("fr", "fr"),
    "kbdpl1": ("en", "pl"),
    "kbdsp": ("es", "es"),
    "kbdit": ("it", "it"),
    "kbdsg": ("de", "de"),
    "kbdsf": ("fr", "fr"),
    "kbdda": ("da", "da"),
    "kbdno": ("no", "no"),
    "kbdsw": ("sv", "sv"),
    "kbdfi": ("fi", "fi"),
    "kbdcz": ("en", "en"),
    "kbdhu": ("en", "en"),
    "kbdpl": ("en", "en"),
    "kbdru": ("en", "en"),
    "kbdusx": ("en", "en"),
}


def names(dll, decimal, altgr, accents):
    """(plain, ext, dead) of layout `dll`: lists of (scan, name) by scan
    code and of (accent, name) in `accents`' order."""
    keys, dead_language = LAYOUTS[dll]
    language = LANGUAGES[keys]
    plain = sorted((scan, name.replace("{decimal}", decimal)) for scan, name in language["plain"].items())
    ext = dict(language["ext"])
    if altgr:
        ext[0x38] = language["altgr"]
    dead_names = LANGUAGES[dead_language]["dead"]
    missing = [a for a in accents if a not in dead_names]
    if missing:
        raise SystemExit(f"{dll}: no name for the dead key(s) {missing!r} in scripts/kbdkeynames.py ({dead_language})")
    return plain, sorted(ext.items()), [(a, dead_names[a]) for a in accents]
