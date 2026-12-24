//! Shell icons: a small built-in set in the Win95 style, and the genuine
//! icons stored in program files (`RT_GROUP_ICON` / `RT_ICON` resources).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{win32::gfx::Rgb, win32::icon, win32::user::Painter};

/// A decoded icon; `None` pixels are transparent.
/// A decoded icon; `None` pixels are transparent.
pub use crate::win32::icon::IconImage as Bitmap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Folder,
    Document,
    TextDocument,
    Picture,
    Program,
    Computer,
    Drive,
    Run,
    ShutDown,
    Shortcut,
    Shield,
    /// Settings: a gear.
    Settings,
    /// A person (accounts).
    User,
    /// A screen (display settings).
    Display,
    /// A brick wall (the firewall).
    Firewall,
    /// An arrow down into a circle (updates).
    Update,
    /// A clock face (date and time).
    Clock,
    /// A screen on a cable (the network, connected).
    Network,
    /// The same, crossed out (no network).
    NoNetwork,
    /// A window with a graph (Task Manager).
    Tasks,
    /// The Bluetooth rune on blue.
    Bluetooth,
    /// A loudspeaker (sound).
    Speaker,
    /// The loudspeaker with one wave (a low volume).
    SpeakerLow,
    /// The loudspeaker crossed out (muted).
    SpeakerMuted,
    /// An aeroplane (airplane mode).
    Airplane,
    /// The Bluetooth rune alone, grey (the radio off).
    BluetoothOff,
    /// The rune on blue between two dots (a device connected).
    BluetoothConnected,
    /// Kinds of device (Bluetooth's lists).
    Keyboard,
    Mouse,
    Headphones,
    Gamepad,
    Phone,
    /// A bell (notices, the notification centre).
    Bell,
    /// The bell struck through (do not disturb).
    BellOff,
    /// A bin with the recycling arrows (the Recycle Bin, #586).
    RecycleBin,
    /// A crescent moon (dark mode, #552).
    Moon,
    /// A sun with its rays (night light, #551).
    Sun,
    /// A person with arms held wide (accessibility, #553).
    Accessibility,
    /// A microphone on its stand (in use, #501).
    Microphone,
    /// The microphone struck through in red (muted, #501).
    MicrophoneMuted,
}

const FOLDER: &str = "\
................\
................\
..ooooo.........\
.oyyyyyo........\
oyyyyyyyoooooo..\
owwwwwwwwwwwwyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
okkkkkkkkkkkkkkk\
................\
................";

const DOCUMENT: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwwwwwwwkkkk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const TEXT_DOCUMENT: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwkkkkwwkkkk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const PICTURE: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwwwwwwwkkkk..\
..kwccccccccwk..\
..kwccyycccBwk..\
..kwccyyccBBwk..\
..kwcccccBBBwk..\
..kwGGcccBBBwk..\
..kwGGGrrrBBwk..\
..kwGGGrrrrrwk..\
..kwccccccccwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const PROGRAM: &str = "\
................\
................\
.LLLLLLLLLLLLLL.\
LaaaaaaaaaaaaaaL\
LaaaaaaaaaawawaL\
LaaaaaaaaaaaaaaL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
.LLLLLLLLLLLLLL.\
................\
................";

const COMPUTER: &str = "\
..kkkkkkkkkkkk..\
..klllllllllllk.\
..klkkkkkkkkglk.\
..klkccccccwglk.\
..klkccccccwglk.\
..klkccccccwglk.\
..klwwwwwwwwglk.\
..kllllllllllgk.\
..kgggggggggggk.\
...kkkkkkkkkkk..\
....kllllllgk...\
..kkkkkkkkkkkkk.\
.kwlllllllllllgk\
.klllllllkkkllgk\
.kgggggggggggggk\
.kkkkkkkkkkkkkkk";

const DRIVE: &str = "\
................\
................\
................\
................\
................\
................\
..kkkkkkkkkkkkk.\
.kwwwwwwwwwwwwgk\
kwllllllllllllgk\
kwllllllllllllgk\
klllllllllllGGgk\
kggggggggggggggk\
.kkkkkkkkkkkkkk.\
................\
................\
................";

const RUN: &str = "\
................\
...kkkkkkkkkkk..\
...kbbbbbbbbbk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kkkkkkkkkkk..\
.......kk.......\
......kkkk......\
.....kkkkkk.....\
.......kk.......\
.......kk.......\
....kkkkkkkk....\
....kllllllk....\
....kkkkkkkk....";

const SHUT_DOWN: &str = "\
................\
..kkkkkkkkkkkk..\
..klllllllllllk.\
..klkkkkkkkkglk.\
..klkbbbbbbwglk.\
..klkbbyybbwglk.\
..klkbbyybbwglk.\
..klkbbbbbbwglk.\
..klwwwwwwwwglk.\
..kllllllllllgk.\
..kgggggggggggk.\
...kkkkkkkkkkk..\
....kllllllgk...\
..kkkkkkkkkkkkk.\
..kgggggggggggk.\
..kkkkkkkkkkkkk.";

/// The firewall: a shield in the accent, with a light edge.
const SHIELD: &str = "\
.......ww.......\
.....wwaaww.....\
...wwaaaaaaww...\
.wwaaaaaaaaaaww.\
.waaaaaawaaaaaw.\
.waaaaaawaaaaaw.\
.waaaaaawaaaaaw.\
.waaawwwwwwwaaw.\
.waaaaaawaaaaaw.\
..waaaaawaaaaw..\
..waaaaawaaaaw..\
...waaaawaaaw...\
....waaawaaw....\
.....waaaaw.....\
......waaw......\
.......ww.......";

/// A down arrow in a blue circle, for updates.
const UPDATE: &str = "\
.....aaaaaa.....\
...aaaaaaaaaa...\
..aaaaawwaaaaa..\
.aaaaaawwaaaaaa.\
.aaaaaawwaaaaaa.\
aaaaaaawwaaaaaaa\
aaaaaaawwaaaaaaa\
aaaawaawwaawaaaa\
aaaaawawwawaaaaa\
aaaaaawwwwaaaaaa\
.aaaaaawwaaaaaa.\
.aaaaaaaaaaaaaa.\
..aaawwwwwwaaa..\
...aaaaaaaaaa...\
.....aaaaaa.....\
................";

/// A gear, for Settings.
const SETTINGS: &str = "\
......llll......\
..ll..lggl..ll..\
.lggllggggllggl.\
.lggggggggggggl.\
..lggggllggggl..\
..lgggl..lgggl..\
llggl......lggll\
lgggl......lgggl\
lgggl......lgggl\
llggl......lggll\
..lgggl..lgggl..\
..lggggllggggl..\
.lggggggggggggl.\
.lggllggggllggl.\
..ll..lggl..ll..\
......llll......";

/// A person's head and shoulders, for accounts.
const USER: &str = "\
................\
......aaaa......\
.....aaaaaa.....\
....aaaaaaaa....\
....aaaaaaaa....\
....aaaaaaaa....\
.....aaaaaa.....\
......aaaa......\
................\
....aaaaaaaa....\
..aaaaaaaaaaaa..\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
................";

/// A screen on its stand, for display settings.
const DISPLAY: &str = "\
................\
LLLLLLLLLLLLLLLL\
LddddddddddddddL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LddddddddddddddL\
LLLLLLLLLLLLLLLL\
......LddL......\
......LddL......\
...LLLLLLLLLL...\
................";

/// A brick wall, for the firewall.
const FIREWALL: &str = "\
................\
oooooooooooooooo\
oyyyyyyoyyyyyyyo\
oyyyyyyoyyyyyyyo\
oooooooooooooooo\
oyyyoyyyyyyyoyyo\
oyyyoyyyyyyyoyyo\
oooooooooooooooo\
oyyyyyyoyyyyyyyo\
oyyyyyyoyyyyyyyo\
oooooooooooooooo\
oyyyoyyyyyyyoyyo\
oyyyoyyyyyyyoyyo\
oooooooooooooooo\
................\
................";

/// A clock face, its hands at three.
const CLOCK: &str = "\
.....LLLLLL.....\
...LLwwwwwwLL...\
..LwwwwkwwwwwL..\
.LwwwwwkwwwwwwL.\
.LwwwwwkwwwwwwL.\
LwwwwwwkwwwwwwwL\
LwwwwwwkwwwwwwwL\
LwwwwwwkkkkkwwwL\
LwwwwwwwwwwwwwwL\
LwwwwwwwwwwwwwwL\
.LwwwwwwwwwwwwL.\
.LwwwwwwwwwwwwL.\
..LwwwwwwwwwwL..\
...LLwwwwwwLL...\
.....LLLLLL.....\
................";

/// A screen on a network cable.
const NETWORK: &str = "\
................\
..kkkkkkkkkkkk..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kkkkkkkkkkkk..\
.......kk.......\
.....kkkkkk.....\
.......LL.......\
.......LL.......\
...LLLLLLLLLL...\
...L........L...\
..LLL......LLL..\
..LLL......LLL..";

/// A dark screen, its cable crossed out.
const NO_NETWORK: &str = "\
................\
..kkkkkkkkkkkk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kkkkkkkkkkkk..\
.......kk.......\
.....kkkkkk.....\
.......LL.r...r.\
.......LL..r.r..\
...LLLLLLLL.r...\
...L.......r.r..\
..LLL.....r...r.\
..LLL...........";

/// The Bluetooth rune, white on a blue oval.
const BLUETOOTH: &str = "\
................\
....aaaaaaaa....\
...aaaawaaaaa...\
...aaaawwaaaa...\
..aaaaawawaaaa..\
..aaawawaawaaa..\
..aaaawwawaaaa..\
..aaaaawwaaaaa..\
..aaaaawwaaaaa..\
..aaaawwawaaaa..\
..aaawawaawaaa..\
..aaaaawawaaaa..\
...aaaawwaaaa...\
...aaaawaaaaa...\
....aaaaaaaa....\
................";

/// The Bluetooth rune alone, grey, with no oval (the radio is off).
const BLUETOOTH_OFF: &str = "\
................\
.......L........\
.......LL.......\
.......L.L......\
....L..L..L.....\
.....L.L.L......\
......LLL.......\
.......L........\
......LLL.......\
.....L.L.L......\
....L..L..L.....\
.......L.L......\
.......LL.......\
.......L........\
................\
................";

/// A keyboard.
const KEYBOARD: &str = "\
................\
................\
................\
LLLLLLLLLLLLLLLL\
L..............L\
L.L.L.L.L.L.L..L\
L..............L\
L..L.L.L.L.L.L.L\
L..............L\
L.L..LLLLLL..L.L\
L..............L\
LLLLLLLLLLLLLLLL\
................\
................\
................\
................";

/// A mouse, its cable up.
const MOUSE: &str = "\
.......L........\
.......L........\
.......L........\
.....LLLLLL.....\
....L...L..L....\
....L...L..L....\
....L...L..L....\
....LLLLLLLL....\
....L......L....\
....L......L....\
....L......L....\
....L......L....\
.....L....L.....\
......LLLL......\
................\
................";

/// Headphones.
const HEADPHONES: &str = "\
................\
.....LLLLLL.....\
...LL......LL...\
..L..........L..\
..L..........L..\
.L............L.\
.L............L.\
.L............L.\
LLLL........LLLL\
LLLL........LLLL\
LLLL........LLLL\
LLLL........LLLL\
LLLL........LLLL\
.LL..........LL.\
................\
................";

/// A game controller.
const GAMEPAD: &str = "\
................\
................\
................\
..LLLLLLLLLLLL..\
.L............L.\
L..L.......L...L\
L.LLL.....L.L..L\
L..L.......L...L\
L..............L\
L....LLLLLL....L\
L...L......L...L\
.LLL........LLL.\
................\
................\
................\
................";

/// A phone.
const PHONE: &str = "\
................\
....LLLLLLLL....\
....L......L....\
....L.LLLL.L....\
....L.L..L.L....\
....L.L..L.L....\
....L.L..L.L....\
....L.L..L.L....\
....L.L..L.L....\
....L.LLLL.L....\
....L......L....\
....L..LL..L....\
....L......L....\
....LLLLLLLL....\
................\
................";

/// The Bluetooth rune on blue between two dots (on, a device connected).
const BLUETOOTH_CONNECTED: &str = "\
................\
....aaaaaaaa....\
...aaaawaaaaa...\
...aaaawwaaaa...\
..aaaaawawaaaa..\
..aaawawaawaaa..\
..aaaawwawaaaa..\
a.aaaaawwaaaaa.a\
a.aaaaawwaaaaa.a\
..aaaawwawaaaa..\
..aaawawaawaaa..\
..aaaaawawaaaa..\
...aaaawwaaaa...\
...aaaawaaaaa...\
....aaaaaaaa....\
................";

/// An aeroplane seen from above, nose up.
const AIRPLANE: &str = "\
.......LL.......\
......LLLL......\
......LLLL......\
......LLLL......\
.....LLLLLL.....\
...LLLLLLLLLL...\
.LLLLLLLLLLLLLL.\
LLLLLLLLLLLLLLLL\
LLL...LLLL...LLL\
......LLLL......\
......LLLL......\
.....LLLLLL.....\
....LLLLLLLL....\
....LLL..LLL....\
................\
................";

/// A sun with its rays (night light).
const SUN: &str = "\
.......L........\
.......L........\
..L....L....L...\
...L.......L....\
.....LLLLL......\
....LLLLLLL.....\
....LLLLLLL.....\
LLL.LLLLLLL.LLL.\
....LLLLLLL.....\
....LLLLLLL.....\
.....LLLLL......\
...L.......L....\
..L....L....L...\
.......L........\
.......L........\
................";

/// A person with arms held wide (accessibility).
const ACCESSIBILITY: &str = "\
.......LL.......\
......LLLL......\
.......LL.......\
................\
LLLLLLLLLLLLLLLL\
.....LLLLLL.....\
......LLLL......\
......LLLL......\
......LLLL......\
.....LL..LL.....\
.....LL..LL.....\
....LL....LL....\
....LL....LL....\
...LL......LL...\
................\
................";

/// A crescent moon (dark mode).
const MOON: &str = "\
................\
.....LLLL.......\
...LLLLL........\
..LLLLL.........\
..LLLL..........\
.LLLLL..........\
.LLLL...........\
.LLLL...........\
.LLLLL..........\
.LLLLL.......L..\
..LLLLL.....LL..\
..LLLLLLLLLLLL..\
...LLLLLLLLLL...\
.....LLLLLL.....\
................\
................";

/// A window showing a graph of the processor's load.
const TASKS: &str = "\
................\
kkkkkkkkkkkkkkkk\
kaaaaaaaaaaaaaak\
kkkkkkkkkkkkkkkk\
kddddddddddddddk\
kddddddddddGGddk\
kdddddddddGddGdk\
kddddddddGddddGk\
kddGdddddGdddddk\
kdGdGdddGddddddk\
kGdddGdGdddddddk\
kddddddGdddddddk\
kddddddddddddddk\
kkkkkkkkkkkkkkkk\
................\
................";

/// A loudspeaker with sound waves (sound).
const SPEAKER: &str = "\
................\
................\
.......k......l.\
......kk...l...l\
.....kLk....l..l\
kkkkkLLk..l..l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kkkkkLLk..l..l.l\
.....kLk....l..l\
......kk...l...l\
.......k......l.\
................\
................";

/// The loudspeaker with its nearest wave only (a low volume).
const SPEAKER_LOW: &str = "\
................\
................\
.......k........\
......kk........\
.....kLk........\
kkkkkLLk..l.....\
kLLLLLLk...l....\
kLLLLLLk...l....\
kLLLLLLk...l....\
kLLLLLLk...l....\
kkkkkLLk..l.....\
.....kLk........\
......kk........\
.......k........\
................\
................";

/// The loudspeaker with a red cross where the waves were (muted).
const SPEAKER_MUTED: &str = "\
................\
................\
.......k........\
......kk........\
.....kLk........\
kkkkkLLk........\
kLLLLLLk.r...r..\
kLLLLLLk..r.r...\
kLLLLLLk...r....\
kLLLLLLk..r.r...\
kkkkkLLk.r...r..\
.....kLk........\
......kk........\
.......k........\
................\
................";

/// A microphone on its stand (a program records, #501).
const MICROPHONE: &str = "\
......kkkk......\
.....kLLLLk.....\
.....kLLLLk.....\
.....kLLLLk.....\
.....kLLLLk.....\
.....kLLLLk.....\
...k.kLLLLk.k...\
...k.kLLLLk.k...\
...k..kkkk..k...\
....k......k....\
.....kkkkkk.....\
.......kk.......\
.......kk.......\
.....kkkkkk.....\
................\
................";

/// The microphone struck through in red (muted, #501).
const MICROPHONE_MUTED: &str = "\
......kkkk....rr\
.....kLLLLk..rr.\
.....kLLLLk.rr..\
.....kLLLLkrr...\
.....kLLLLrr....\
.....kLLLrrk....\
...k.kLLrrLk.k..\
...k.kLrrLLk.k..\
...k..rrkk..k...\
....krr....k....\
....rrkkkkk.....\
...rr..kk.......\
..rr...kk.......\
.rr..kkkkkk.....\
rr..............\
................";

/// A bell (notices).
const BELL: &str = "\
................\
.......kk.......\
......kLLk......\
.....kLLLLk.....\
....kLLLLLLk....\
....kLLLLLLk....\
....kLLLLLLk....\
....kLLLLLLk....\
...kLLLLLLLLk...\
...kLLLLLLLLk...\
..kLLLLLLLLLLk..\
..kkkkkkkkkkkk..\
......kLLk......\
.......kk.......\
................\
................";

/// The bell struck through (do not disturb).
const BELL_OFF: &str = "\
.r..............\
..r....kk.......\
...r..kLLk......\
....rkLLLLk.....\
....krLLLLLk....\
....kLrLLLLk....\
....kLLrLLLk....\
....kLLLrLLk....\
...kLLLLLrLLk...\
...kLLLLLLrLk...\
..kLLLLLLLLrLk..\
..kkkkkkkkkkrk..\
......kLLk...r..\
.......kk.....r.\
...............r\
................";

/// A grey bin with a lid and the recycling arrows in green.
const RECYCLE_BIN: &str = "\
................\
.....kkkkkk.....\
..kkkkkkkkkkkk..\
..kLLLLLLLLLLk..\
..kkkkkkkkkkkk..\
...kLLLLLLLLk...\
...kLLLGGLLLk...\
...kLLGLLGLLk...\
...kLGGLLLGLk...\
...kLLLLLLGLk...\
...kLGLLLGGLk...\
...kLGLLGLLLk...\
...kLLGGLLLLk...\
...kLLLLLLLLk...\
....kkkkkkkk....\
................";

/// The shortcut overlay arrow, drawn at the icon's bottom-left.
const SHORTCUT: &str = "\
kkkkkkkk\
kwwwwwwk\
kwwkkkwk\
kwwwkkwk\
kwwkwkwk\
kwkwwwwk\
kwwwwwwk\
kkkkkkkk";

fn color(code: u8) -> Option<Rgb> {
    Some(match code {
        b'k' => 0x000000,
        b'w' => 0xFFFFFF,
        b'g' => 0x808080,
        b'l' => 0xC0C0C0,
        // Folders: a warm amber rather than Win95's pure yellow.
        b'y' => 0xF4C752,
        b'o' => 0xB8862B,
        // The generic program: a dark window with an accent title bar.
        b'a' => 0x4C8DFF,
        b'd' => 0x2C2C31,
        // The shell's symbols (an aeroplane, a moon): secondary text's
        // colour, so they read on both looks' tiles.
        b'L' => crate::win32::theme::text_secondary(),
        b'b' => 0x000080,
        b'c' => 0x00FFFF,
        b'B' => 0x0000FF,
        b'r' => 0xFF0000,
        b'G' => 0x008000,
        b'Y' => 0xF2C46D,
        _ => return None,
    })
}

fn from_art(art: &str) -> Bitmap {
    let side = (art.len() as f64).sqrt() as i32;
    Bitmap {
        width: side,
        height: side,
        pixels: art.bytes().map(color).collect(),
    }
}

pub fn builtin(icon: Builtin) -> Bitmap {
    from_art(match icon {
        Builtin::Folder => FOLDER,
        Builtin::Document => DOCUMENT,
        Builtin::TextDocument => TEXT_DOCUMENT,
        Builtin::Picture => PICTURE,
        Builtin::Program => PROGRAM,
        Builtin::Computer => COMPUTER,
        Builtin::Drive => DRIVE,
        Builtin::Run => RUN,
        Builtin::ShutDown => SHUT_DOWN,
        Builtin::Shortcut => SHORTCUT,
        Builtin::Shield => SHIELD,
        Builtin::Settings => SETTINGS,
        Builtin::User => USER,
        Builtin::Display => DISPLAY,
        Builtin::Firewall => FIREWALL,
        Builtin::Update => UPDATE,
        Builtin::Clock => CLOCK,
        Builtin::Network => NETWORK,
        Builtin::NoNetwork => NO_NETWORK,
        Builtin::Tasks => TASKS,
        Builtin::Bluetooth => BLUETOOTH,
        Builtin::Speaker => SPEAKER,
        Builtin::SpeakerLow => SPEAKER_LOW,
        Builtin::SpeakerMuted => SPEAKER_MUTED,
        Builtin::Airplane => AIRPLANE,
        Builtin::BluetoothOff => BLUETOOTH_OFF,
        Builtin::BluetoothConnected => BLUETOOTH_CONNECTED,
        Builtin::Keyboard => KEYBOARD,
        Builtin::Mouse => MOUSE,
        Builtin::Headphones => HEADPHONES,
        Builtin::Gamepad => GAMEPAD,
        Builtin::Phone => PHONE,
        Builtin::Bell => BELL,
        Builtin::BellOff => BELL_OFF,
        Builtin::RecycleBin => RECYCLE_BIN,
        Builtin::Moon => MOON,
        Builtin::Sun => SUN,
        Builtin::Accessibility => ACCESSIBILITY,
        Builtin::Microphone => MICROPHONE,
        Builtin::MicrophoneMuted => MICROPHONE_MUTED,
    })
}

/// A yellow triangle with "!" (connected, but no internet).
const NO_INTERNET: &str = "\
...k...\
..kYk..\
..kkk..\
.kYkYk.\
.kYYYk.\
kYYkYYk\
kkkkkkk";

/// A red cross (not connected).
const CROSS: &str = "\
rr...rr\
rrr.rrr\
.rrrrr.\
..rrr..\
.rrrrr.\
rrr.rrr\
rr...rr";

/// The network icon of the notification area for what it shows
/// (`wlan::shown`): a cable, Wi-Fi's fan with its signal (lit arcs, the
/// rest dim, so the level is told by shape), airplane mode; a triangle
/// with "!" when the internet is not there, a cross when not connected.
/// `wifi`: the computer has Wi-Fi (its fan, crossed, for disconnected).
pub fn network(shown: super::wlan::Shown, wifi: bool) -> Bitmap {
    use super::wlan::{Reach, Shown};
    let fan = |bars: u8| {
        let mut bitmap = Bitmap { width: 16, height: 16, pixels: vec![None; 256] };
        for (x, y, ring) in super::net_panel::wifi_pixels(16) {
            bitmap.pixels[(y * 16 + x) as usize] = Some(if ring < bars { 0xFFFFFF } else { 0x5C5C64 });
        }
        bitmap
    };
    let (mut base, badge) = match shown {
        Shown::Airplane => (builtin(Builtin::Airplane), None),
        Shown::Cable(reach) => (builtin(Builtin::Network), matches!(reach, Reach::NoInternet | Reach::SignIn).then_some(NO_INTERNET)),
        Shown::Wifi { bars, reach } => (fan(bars.max(1)), matches!(reach, Reach::NoInternet | Reach::SignIn).then_some(NO_INTERNET)),
        Shown::Connecting => (fan(0), None),
        Shown::Disconnected if wifi => (fan(0), Some(CROSS)),
        Shown::Disconnected => (builtin(Builtin::NoNetwork), None),
    };
    if let Some(art) = badge {
        let badge = from_art(art);
        for y in 0..badge.height {
            for x in 0..badge.width {
                if let Some(rgb) = badge.pixels[(y * badge.width + x) as usize] {
                    base.pixels[((y + 9) * 16 + x + 9) as usize] = Some(rgb);
                }
            }
        }
    }
    base
}

/// Draw `bitmap` scaled to `size` pixels square with its top-left at (x, y).
pub fn draw(p: &mut Painter<'_>, bitmap: &Bitmap, x: i32, y: i32, size: i32, selected: bool) {
    // Zoomed (#1802): drawn at its size on the screen from the bitmap.
    if p.zoom.active() {
        let (zoom, side) = (p.zoom, p.zoom.size(size));
        return p.unzoomed(|p| draw(p, bitmap, zoom.map_x(x), zoom.map_y(y), side, selected));
    }
    for dy in 0..size {
        let sy = dy * bitmap.height / size;
        for dx in 0..size {
            let sx = dx * bitmap.width / size;
            let Some(mut rgb) = bitmap.pixels[(sy * bitmap.width + sx) as usize] else {
                continue;
            };
            if selected && (dx + dy) % 2 == 0 {
                // Selected icons are dithered with the accent.
                rgb = crate::win32::theme::accent();
            }
            p.pixel(x + dx, y + dy, rgb);
        }
    }
}

/// Draw the shortcut arrow over an icon drawn at (x, y) with `size`.
pub fn draw_shortcut_overlay(p: &mut Painter<'_>, x: i32, y: i32, size: i32) {
    let overlay = builtin(Builtin::Shortcut);
    let side = if size >= 32 { 10 } else { 8 };
    draw(p, &overlay, x, y + size - side, side, false);
}

// ── Icons inside PE files ────────────────────────────────────────────────

/// The program's first icon at `size` (16 or 32), decoded.
pub fn from_pe(bytes: &[u8], size: i32) -> Option<Bitmap> {
    from_pe_at(bytes, size, 0)
}

/// Icon `index` of a program file (32- or 64-bit) at `size`, as a
/// shortcut's icon location names it: the index-th icon group, or with a
/// negative index the group with the resource id -`index`.
pub fn from_pe_at(bytes: &[u8], size: i32, index: i32) -> Option<Bitmap> {
    use crate::kernel::resources;
    const RT_ICON: u32 = 3;
    const RT_GROUP_ICON: u32 = 14;
    let image = crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?;
    let name = if index < 0 {
        index.unsigned_abs()
    } else {
        *resources::names(&image, RT_GROUP_ICON).get(index as usize)?
    };
    let group = resources::find(&image, RT_GROUP_ICON, Some(name))?;
    let id = icon::pick(group, size)?;
    let bitmap = icon::decode_dib(resources::find(&image, RT_ICON, Some(id))?)?;
    Some(icon::scale(&bitmap, size))
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn builtin_icons_are_square() {
        for icon in [
            Builtin::Folder,
            Builtin::Computer,
            Builtin::Picture,
            Builtin::Shortcut,
            Builtin::Settings,
            Builtin::User,
            Builtin::Display,
            Builtin::Firewall,
            Builtin::Clock,
            Builtin::Network,
            Builtin::NoNetwork,
            Builtin::Tasks,
            Builtin::Bluetooth,
            Builtin::Speaker,
            Builtin::SpeakerLow,
            Builtin::SpeakerMuted,
            Builtin::BluetoothOff,
            Builtin::BluetoothConnected,
            Builtin::Keyboard,
            Builtin::Mouse,
            Builtin::Headphones,
            Builtin::Gamepad,
            Builtin::Phone,
            Builtin::Bell,
            Builtin::BellOff,
            Builtin::Moon,
            Builtin::Sun,
            Builtin::Accessibility,
            Builtin::Microphone,
            Builtin::MicrophoneMuted,
        ] {
            let bitmap = builtin(icon);
            if icon != Builtin::Shortcut {
                assert_eq!((bitmap.width, bitmap.height), (16, 16), "{icon:?}");
            }
            assert_eq!(bitmap.pixels.len() as i32, bitmap.width * bitmap.height);
        }
        let bluetooth = builtin(Builtin::Bluetooth);
        assert_eq!((bluetooth.width, bluetooth.height), (16, 16));
    }

    /// An icon group naming one 2x2 icon `id`, and that icon: a 32-bit
    /// DIB of `color` with an all-opaque mask.
    pub(crate) fn icon_resources(group: u32, id: u32, color: u32) -> Vec<(u32, u32, Vec<u8>)> {
        let mut dib = Vec::new();
        for value in [40u32, 2, 4] {
            dib.extend(value.to_le_bytes());
        }
        dib.extend(1u16.to_le_bytes());
        dib.extend(32u16.to_le_bytes());
        dib.extend([0u8; 24]);
        for _ in 0..4 {
            dib.extend((color | 0xFF00_0000).to_le_bytes());
        }
        dib.extend([0u8; 8]); // AND mask: two rows of 4 bytes
        let mut entry = vec![2u8, 2, 0, 0, 1, 0, 32, 0];
        entry.extend((dib.len() as u32).to_le_bytes());
        entry.extend((id as u16).to_le_bytes());
        let mut directory = vec![0u8, 0, 1, 0, 1, 0];
        directory.extend(entry);
        vec![(14, group, directory), (3, id, dib)]
    }

    #[test]
    fn a_64_bit_programs_icons_are_read_by_index_or_id() {
        // Firefox is a 64-bit program: its shortcut shows its own icon.
        let mut resources = icon_resources(1, 1, 0xFF0000);
        resources.extend(icon_resources(32, 2, 0x00FF00));
        for is64 in [true, false] {
            let bytes = crate::kernel::resources::testing::image_with(is64, &resources);
            let first = from_pe(&bytes, 16).expect("an icon");
            assert_eq!((first.width, first.height), (16, 16));
            assert_eq!(first.pixels[0], Some(0xFF0000));
            // Index 1: the second group; -32: the group with id 32.
            for index in [1, -32] {
                let second = from_pe_at(&bytes, 32, index).expect("the second icon");
                assert_eq!(second.pixels[0], Some(0x00FF00), "{index}");
            }
            assert!(from_pe_at(&bytes, 32, 2).is_none());
        }
    }

    #[test]
    fn program_icons_are_read_from_pe_resources() {
        let Some(bytes) = crate::test_binary("win95/NOTEPAD.EXE") else {
            return;
        };
        let large = from_pe(&bytes, 32).expect("Notepad has an icon");
        assert_eq!((large.width, large.height), (32, 32));
        let opaque = large.pixels.iter().filter(|p| p.is_some()).count();
        assert!(
            opaque > 200 && opaque < 1024,
            "icon has a transparent outline, {opaque} opaque pixels"
        );
        let small = from_pe(&bytes, 16).unwrap();
        assert_eq!(small.width, 16);
    }
}
