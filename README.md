# AndroLinx

Phone calls and the clipboard, shared between a Linux desktop (Wayland) and
your Android devices over Wi-Fi, in the spirit of what macOS does with an
iPhone.

- Text copied on one device is on the clipboard of the others, with a
  history of what was copied.
- Text messages (SMS) of the phone can be read and answered on the computer
  and on the tablet, and a new one shows up there when it arrives.
- A call to the phone rings on the computer and on the tablet. Answer it,
  decline it, or place a new one from there, with the phone's contacts and
  recent calls at hand.
- Talk on the computer's or the tablet's microphone and speakers while the
  phone lies anywhere on the same network. Hold, swap and merge calls.
- No account, no server, no Bluetooth: the devices talk to each other
  directly, encrypted, on your own network.

Every device is a peer. A tablet runs the same app as the phone and behaves
like the Linux desktop: it receives the clipboard and uses the phone's line.

<p>
  <img src="docs/screenshots/android-home.png" width="230" alt="Phone: home screen with paired devices">
  <img src="docs/screenshots/client-call.png" width="230" alt="Tablet: a call carried from the phone">
  <img src="docs/screenshots/linux-incoming.png" width="300" alt="Linux: incoming call popup">
</p>

The pictures in this document were taken on Android emulators with made-up
names and numbers.

## Contents

- [Requirements](#requirements)
- [Install](#install)
- [First use](#first-use)
- [Using it on Linux](#using-it-on-linux)
- [Using it on Android](#using-it-on-android)
- [Text messages (SMS)](#text-messages-sms)
- [The shell helper](#the-shell-helper)
- [Status and limits](#status-and-limits)
- [Security](#security)
- [Troubleshooting](#troubleshooting)
- [Development](#development)
- [License](#license)

## Requirements

**Network.** All devices on the same Wi-Fi or LAN, able to reach each other
on TCP port 47110. Discovery uses mDNS (UDP 5353); without it, devices are
added by IP address.

**Linux computer**

| Needed | For |
|---|---|
| A Wayland compositor with `ext-data-control-v1` or `wlr-data-control` | Clipboard |
| `wlr-layer-shell` in the compositor | Call popup and phone panel |
| GTK 3 and gtk-layer-shell | Popup, panel |
| PipeWire with `pw-cat`, or PulseAudio with `pacat` | Call audio (`androlinx sound-check` tests it) |
| `pw-cli` and the `aec/libspa-aec-webrtc` plugin, or PulseAudio's `module-echo-cancel` (optional) | Echo cancelling and noise suppression during calls |
| A system tray that shows StatusNotifierItem icons (optional) | Tray icon |
| `adb` from Android platform tools (optional) | Starting the phone's helper from the computer |
| Rust toolchain (stable) | Building |

**Which desktops.** The Android side is the same everywhere. On Linux,
three things depend on the desktop:

| Desktop | Clipboard sync | Call popup and phone panel | Tray icon |
|---|---|---|---|
| Sway, Hyprland, niri, labwc, river, Wayfire and other wlroots-style compositors | Yes | Layered: on top, in a corner | With a bar that has a tray (e.g. waybar) |
| KDE Plasma 6 | Yes (`ext-data-control-v1`) | Layered | Yes |
| COSMIC | Yes | Layered | Yes |
| GNOME | No | Ordinary window | With the AppIndicator extension |
| Any X11 session | No | Ordinary window | Yes |

Calls, call audio, text messages and the command line work on all of them.
Where clipboard sync is not available, `androlinx status` and the tray's
tooltip say so; text copied on a phone still shows up in
`androlinx history`. It is developed on a Smithay-based compositor, and
every row was tried; see [Desktop checks](#desktop-checks).

**Android phone or tablet**

| Needed | For |
|---|---|
| Android 12 or newer | The app |
| A SIM or eSIM in one device | Calls and text messages; a device without one is a client of the phone |
| The SMS permission for the app on the phone | Text messages on the other devices |
| Developer options with Wireless debugging or USB debugging | Starting the helper (no root) |
| JDK 17 and the Android SDK (platform 35) | Building |

The build tools are only needed to build it yourself; the packages below
need none of them.

## Install

### From the packages (nothing to build)

Each release on GitHub carries ready-made files:

| File | What it is |
|---|---|
| `androlinx-<version>-linux-x86_64.tar.gz` | The Linux programs with `install.sh` and `uninstall.sh` |
| `AndroLinx-<version>.apk` | The app, for the phone and for a tablet |
| `androlinx-<version>-android.tar.gz` | The same app with `install-android.sh`, to install it from a computer |
| `SHA256SUMS` | Checksums of the files |

**Linux**

```sh
tar xzf androlinx-*-linux-x86_64.tar.gz
cd androlinx-*-linux-x86_64
./install.sh              # into ~/.local; add --autostart to start the tray with the session
androlinx-ui tray
```

Nothing needs to be compiled: the programs are built for x86-64 Linux with
glibc 2.34 or newer (Ubuntu 22.04, Debian 12, Fedora 35, current Arch,
openSUSE Tumbleweed and later). On other processors, or older systems, build
from source.

`install.sh` copies two programs, the desktop entry and the helper start
script, and tells you if a library is missing. GTK 3, gtk-layer-shell and
PipeWire come from the distribution's package manager; they are not in the
package. `./uninstall.sh` removes it again (`--purge` also forgets the
pairings). `PREFIX=/usr/local sudo ./install.sh` installs for all users.

**Android**

Either open `AndroLinx-<version>.apk` on the device (Android asks once to
allow installing from that source) and then use "Set up on this device" in
the app to start the helper; or, from a computer with `adb`:

```sh
tar xzf androlinx-*-android.tar.gz
cd androlinx-*-android
./install-android.sh      # installs the app and starts its helper
```

Open TCP port 47110 (and UDP 5353 for discovery) in the firewall if there is
one.

### From source

Linux:

```sh
cd linux
cargo build --release
install -Dm755 target/release/androlinx target/release/androlinx-ui -t ~/.local/bin
install -Dm644 ../contrib/androlinx.desktop -t ~/.local/share/applications
```

Android:

```sh
cd android
./gradlew assembleRelease        # signed with the debug key unless a release key is set
adb install app/build/outputs/apk/release/app-release.apk
```

Install the same APK on the phone and on any tablet.

`scripts/package.sh` does both and writes the packages described above to
`dist/`.

To make a release, set the new version everywhere with
`scripts/bump-version.sh 0.3.0`, commit, and push a matching tag:

```sh
scripts/bump-version.sh 0.3.0
git commit -am "Release 0.3.0"
git tag -a v0.3.0 -m "AndroLinx 0.3.0"
git push origin main v0.3.0
```

GitHub then builds the packages and attaches them to the release
(`.github/workflows/release.yml`); it stops if the tag and the version in the
files differ. The app's version code follows its version (0.3.0 → 300), so
each release installs over the one before, provided both are signed with the
same key.

## First use

1. **Start the computer side.** Launch **AndroLinx** from your application
   launcher, or run `androlinx-ui tray`. This puts an icon in the tray,
   starts the daemon, and starts the helper on a phone attached over adb.
2. **Open the app on the phone** and grant what it asks for: notifications,
   phone, contacts, call log, text messages and microphone. Tap "Allow running in the
   background" when it is offered.
3. **Pair.** The computer appears under "Devices" on the phone; tap **Pair**.
   If it does not appear, tap **Add** and enter the computer's IP address.
   Both sides show a six digit code. Accept on both only if the codes are
   the same.
4. **Start the helper** (see [The shell helper](#the-shell-helper)) to get
   automatic clipboard capture and call audio on your other devices.
5. **Tablet:** install the app, open it, and pair it with the phone the same
   way. Pair it with the computer too if you want the clipboard to go
   between those two directly.

<p>
  <img src="docs/screenshots/android-pairing.png" width="230" alt="Phone: pairing request with code">
  <img src="docs/screenshots/linux-pairing.png" width="300" alt="Linux: pairing request with the same code">
</p>

## Using it on Linux

### Tray and phone panel

Left click on the tray icon opens the phone panel; click again to close it.
The menu lists the devices and has "Clipboard history", "Restart phone
helper" and "Quit". The icon is green with a device connected, grey with
none, red while a call rings and amber during a call; its tooltip names the
caller and where the call is being talked.

<p>
  <img src="docs/screenshots/linux-panel-keypad.png" width="270" alt="Linux panel: keypad">
  <img src="docs/screenshots/linux-panel-contacts.png" width="270" alt="Linux panel: contacts">
  <img src="docs/screenshots/linux-panel-recents.png" width="270" alt="Linux panel: recent calls">
</p>

- Type a number and press Enter to call it, or type a name to search the
  contacts (Enter calls the first match). Click a contact or a recent call
  to call it.
- During a call the keypad sends key tones.
- Escape closes the panel. It takes the keyboard when it opens and hands it
  back to the window that had it when the pointer leaves the panel.
- `androlinx-ui phone` opens the panel directly; bind it to a key.

### Calls

The daemon opens a popup for pairing requests, ringing calls and calls
handled from the computer (`--no-ui` turns that off).

<p>
  <img src="docs/screenshots/linux-incoming.png" width="300" alt="Linux: incoming call">
  <img src="docs/screenshots/linux-call.png" width="300" alt="Linux: call in progress">
</p>

"Talk here" moves the conversation to the computer's microphone and
speakers, "To phone" moves it back. With two calls, the cards have Swap and
Merge. The volume slider sets how loud the caller is.

"Hide" in the corner of the call card puts the popup away for the rest of
the call, when it covers something you need; the call and its audio go on.
Click the tray icon (or "Show call" in its menu) to bring it back. A new
call, ringing or dialed, brings it back by itself. "Ignore" on a ringing call
puts away only that call's popup; it keeps ringing on the phone. Where the
popup is an ordinary window (GNOME, X11), closing the window does the same.
`androlinx popup hide` and `androlinx popup show` do the same from the
command line, for a key binding.

When the phone or the computer moves to another Wi-Fi access point during a
call (a repeater and the router, for example), the call stays where it is
being talked and its audio comes back by itself within a few seconds. If the
device is not back within 20 seconds, the audio returns to the phone.

### Text messages

The panel has a "Messages" tab; see [Text messages (SMS)](#text-messages-sms).

### Clipboard

Copy as usual: text goes to the paired devices and what they copy arrives
here. The tray menu's "Clipboard history" has the last entries; choosing one
copies it again, here and on the other devices. The history holds 50 texts,
lives in memory only, and is gone when the daemon stops.

### Command line

```
androlinx-ui tray             tray icon; starts the daemon and the helper
androlinx-ui phone            phone panel: keypad, contacts, recents, messages

androlinx status              devices, pairing requests, calls, whether clipboard sync works here
androlinx status --json       the same as JSON
androlinx watch               every change of that state, as JSON lines
androlinx connect <address>   connect to a device by IP (host or host:port) and keep it
androlinx pair <device>       accept a pairing request (--reject to decline)
androlinx forget <device>     unpair

androlinx dial <number>       call through the phone, talk here
androlinx dial <number> --no-audio   call through the phone, talk on the phone
androlinx answer | reject | hangup
androlinx hold | resume | merge   hold the call, take the held one back (swap), join two calls
androlinx audio on|off        move the current call's audio here / back to the phone
androlinx mute on|off
androlinx volume <percent>    how loud the caller is (100 = as received)
androlinx dtmf <digits>       key tones into the current call
androlinx popup hide|show     put the call popup away until the call ends / bring it back
androlinx contacts [text]     the phone's contacts
androlinx log                 the phone's recent calls

androlinx sms                 the phone's text message conversations
androlinx sms <number|name>   one conversation
androlinx sms <number> <text> send a text message through the phone

androlinx clip <text>         put text on the clipboard of all devices
androlinx history             what was copied, newest first
androlinx history --use <n>   copy entry n again, here and on the other devices
androlinx history --clear     forget the history

androlinx sound-check         check that call audio plays and records here (--seconds <n>, default 3)
androlinx helper [serial]     start the helper on phones attached over adb (--restart to start it again)
androlinx daemon              the daemon alone, without the tray
```

`androlinx sound-check` opens the microphone and the speakers the way a call
does, plays silence and counts what the microphone delivers; nothing recorded
is kept. It names the sound server it used.

`androlinx daemon` takes `--port <port>` (default 47110), `--name <name>`
(shown on the other devices; the host name by default), `--data-dir <dir>`
(identity and paired devices), `--no-ui` (no popup for calls and pairing),
`--no-clipboard` and `--no-mdns`. To run it without the tray, use
`androlinx daemon` or the systemd user unit in `contrib/androlinx.service`.

Environment variables:

| Variable | Effect |
|---|---|
| `ANDROLINX_AUDIO=pipewire` or `pulse` | Sound server for call audio; by default PipeWire when it runs, otherwise PulseAudio |
| `ANDROLINX_NO_EC=1` | Call audio without echo cancelling and noise suppression |
| `ANDROLINX_SOCK=<path>` | Control socket of the daemon, for running a second one |
| `RUST_LOG=debug` | More detail in the daemon's log |

## Using it on Android

The app decides its role from the SIM. With a SIM (or eSIM) the device
shares its calls with your other devices and can also use another phone's
line; the sharing can be switched off in Settings. Without a SIM it is only
a client: the phone's calls ring on it, and its "Phone" screen has the
phone's keypad, contacts and recent calls.

<p>
  <img src="docs/screenshots/android-home.png" width="230" alt="Phone: home">
  <img src="docs/screenshots/client-home.png" width="230" alt="Tablet: home">
  <img src="docs/screenshots/android-settings.png" width="230" alt="Settings">
</p>

- **Home** shows this device, what needs attention (pairing requests,
  missing permissions, the helper), and the paired devices. Pull down to try
  offline devices again right away and to search the network again.
- **Settings** has the device name, call sharing, the helper, when to stay
  reachable with the screen off, and **Exit AndroLinx**.

### Calls on a tablet or second phone

<p>
  <img src="docs/screenshots/client-keypad.png" width="200" alt="Keypad">
  <img src="docs/screenshots/client-contacts.png" width="200" alt="The phone's contacts">
  <img src="docs/screenshots/client-recents.png" width="200" alt="The phone's recent calls">
</p>

"Phone" has the keypad (long press 0 for +), the phone's contacts and its
recent calls. Pull a list down to read it from the phone again.

<p>
  <img src="docs/screenshots/client-incoming.png" width="200" alt="Incoming call over another screen">
  <img src="docs/screenshots/client-ringing.png" width="200" alt="Incoming call: Decline or Answer">
  <img src="docs/screenshots/client-call.png" width="200" alt="Call screen">
  <img src="docs/screenshots/client-call-keypad.png" width="200" alt="Keypad during a call">
</p>

A call taken or placed here opens the call screen. Its controls stand in an
even grid (mute, keypad, speaker, hold, add a call, merge, move the audio
back to the phone; only the ones that apply are shown) above a wide **End
call** button. On a wide screen the caller is on the left and the controls
are on the right; on a screen too short for everything, it scrolls.

<p>
  <img src="docs/screenshots/tablet-call-landscape.png" width="520" alt="Call screen on a tablet in landscape">
  <img src="docs/screenshots/client-notification.png" width="200" alt="Call notification">
</p>

The call notification has Hang up, Mute and Hold.

Hold, merge, per-call control and real key tones need Android's "manage
ongoing calls" permission for the app on the phone. It cannot be granted
from the screen; the helper grants it the first time it runs, and it stays
granted.

### Text messages

See [Text messages (SMS)](#text-messages-sms).

### Clipboard

With the helper running on a device, what you copy there is sent by itself.
Without it, Android does not let an app see the clipboard in the background:
send it with the "Send clipboard" tile, the button in the app's
notification, or by sharing text to "Send to my devices".

<p>
  <img src="docs/screenshots/android-clipboard.png" width="230" alt="Clipboard history">
</p>

"Clipboard history" lists what was copied here and on the paired devices,
with the device it came from. Tap an entry to copy it again, here and on the
other devices. The history holds 50 texts, lives in memory only, and is gone
when the app stops. Text that Android marks as sensitive (password managers
do that) is neither sent nor listed.

### Staying reachable

A phone that has gone to sleep does not answer on the network (measured on a
Pixel 9 Pro: Wi-Fi stays connected, but about 40 seconds after the screen
goes off nothing reaches the app until the screen is on again). The app
therefore keeps the processor and Wi-Fi awake, which costs battery. Under
"Stay reachable with the screen off" you choose when: while a paired device
is connected (kept for five minutes after the last one disconnects), while
charging, or always. The first two are on by default. With all three off,
calls, contacts and the clipboard work only while the screen is on.

### Exit

"Exit AndroLinx" in Settings, or "Exit" in the app's notification, stops
everything on that device: it disconnects from the other devices, removes
the notification and releases the locks. It stays stopped, also after a
reboot or an app update, until you open the app again. The helper is not
killed: it waits, and continues when the app is opened.

## Text messages (SMS)

The phone's SMS can be read and answered on the computer and on a tablet.
The messages stay on the phone: the other devices ask for them when you look,
and send through the phone.

### 1. On the phone: allow it

Open AndroLinx on the phone and tap **Grant** on the "Permissions needed"
card to give it the SMS permission. "Share this phone's text messages" in
Settings is on by default; switch it off to keep messages on the phone only.
The phone's own messaging app stays the default one, and a message sent from
another device is stored on the phone like any other.

<p>
  <img src="docs/screenshots/android-sms-permission.png" width="230" alt="Phone: the app asks for the SMS permission">
  <img src="docs/screenshots/android-settings.png" width="230" alt="Phone: Share this phone's text messages in Settings">
</p>

### 2. On a tablet or second phone

Once the phone shares its messages, a **Messages** tile appears on the home
screen. It lists the conversations (pull down to read them again); tap one to
read and answer it, or "New" to write to a number.

<p>
  <img src="docs/screenshots/client-home.png" width="200" alt="Tablet: home with the Messages tile">
  <img src="docs/screenshots/client-messages.png" width="200" alt="Tablet: conversations">
  <img src="docs/screenshots/client-thread.png" width="200" alt="Tablet: one conversation">
</p>

A message arriving on the phone shows a notification here. Tap it to open
the conversation, or answer straight from the notification with Reply.

<p>
  <img src="docs/screenshots/client-message-notification.png" width="200" alt="Tablet: notification of a new message">
  <img src="docs/screenshots/client-message-reply.png" width="200" alt="Tablet: answering from the notification">
</p>

### 3. On Linux

The panel's **Messages** tab lists the conversations. Click one to read and
answer it; type a number (or a name) in the field at the top and press Enter
to start a new one. A message arriving on the phone opens a card with Reply
(opens the conversation) and Dismiss.

<p>
  <img src="docs/screenshots/linux-panel-messages.png" width="330" alt="Linux panel: conversations">
  <img src="docs/screenshots/linux-panel-thread.png" width="330" alt="Linux panel: one conversation">
  <img src="docs/screenshots/linux-message.png" width="220" alt="Linux: cards for arrived messages">
</p>

### 4. From the command line

```console
$ androlinx sms
* 2026-12-20 21:06  Alice Martin           Great. Bring the charger please
  2026-12-20 21:06  Bob Chen               > Sure, in ten minutes
* 2026-12-20 21:06  Carla Gomez            Your parcel is ready for pickup at the front desk.

$ androlinx sms "Alice Martin"
2026-12-20 21:04  them Are we still on for lunch at 13:00?
2026-12-20 21:04  me   Yes, see you there
2026-12-20 21:06  them Great. Bring the charger please

$ androlinx sms 5550102 Sure, in ten minutes
Sent to 5550102.
```

`*` marks a conversation with unread messages, `>` a last message that was
sent from the phone's side. The other side can be given as a number, or as
the name of an existing conversation.

### 5. How it travels

A device that shares its messages announces the `sms` capability. The others
ask it for the conversation list or one conversation, ask it to send, and
are told when a message arrives; everything goes over the same paired,
encrypted connection as calls and the clipboard. The messages are in
[docs/PROTOCOL.md](docs/PROTOCOL.md) (`query`, `data`, `sms_send`, `sms`).

### Limits

- Only SMS: no MMS (pictures, group messages) and no RCS chats.
- Messages read on another device are not marked as read on the phone.
- Nothing is stored on the other devices.
- A paired device can read and send the phone's messages, which often carry
  login codes. Pair only your own devices.

## The shell helper

Android does not let an app read the clipboard in the background or touch
call audio. The adb shell user may do both, so the app ships a small helper
that runs as that user. It needs no root, and has to be started after each
reboot of the phone. There are two ways.

**From a computer** with the phone on USB or wireless debugging:

```sh
androlinx helper        # also done by the tray when it starts
```

**From the phone itself, no computer.** The app contains an adb client that
talks to the phone's own Wireless debugging:

<p>
  <img src="docs/screenshots/android-helper-setup.png" width="230" alt="Helper setup steps in the app">
</p>

1. Connect the phone to Wi-Fi and turn on Wireless debugging in Developer
   options.
2. In AndroLinx tap "Set up on this device" on the home screen. When the
   helper is already running (started from a computer), that card is not
   there: use Settings › Helper › "Set up starting from this device".
3. Tap "Open Developer options". AndroLinx puts up a "Set up the helper"
   notification. Allow notifications if asked, then tap the button again.
4. Open Wireless debugging and tap "Pair device with pairing code". A dialog
   shows a six digit code and an address with a port.
5. Leave that dialog open, pull down the notifications, tap "Enter code" on
   the AndroLinx notification and type the six digit code. (Android closes
   the pairing dialog when Settings leaves the screen, so the code cannot be
   typed in the app.)

If it does not work:

- **The notification keeps saying "Set up the helper".** The app did not
  notice the pairing dialog by itself. Type the port and the code as the
  dialog shows them, for example `37123 123456`. Use the port from the
  pairing dialog, not the one on the Wireless debugging page: they differ.
- **"Pairing failed".** The dialog was closed or shows a new code. Open it
  again and type the code it shows now.
- **No notification.** Notifications for AndroLinx are off, or the "Helper
  setup" category is.

That is done once. From then on the app starts the helper by itself: when
the app starts after a reboot, when Wi-Fi comes back, and when the helper
disappears. If Wireless debugging is off the app switches it on for the few
seconds it needs and off again; Android only allows that on a Wi-Fi network
where Wireless debugging was allowed before ("Always allow on this network").

The helper keeps running after the cable is unplugged, restarts itself after
an app update, and only talks to the app (loopback socket, random token
delivered through a channel only shell can use).

Without the helper: copied text is sent when you open the app, tap "Send
clipboard" in its notification, or share text to "Send to my devices"; calls
can be answered and dialed remotely but are heard on the phone.

## Status and limits

Built and tested against Android emulators (Android 16 and 17, stock AOSP
images, not rooted) and a Smithay-based compositor. On physical devices
(Pixel 9 Pro with GrapheneOS, Pixel Tablet) pairing, the clipboard,
contacts, the call log, dialing and the helper have run; hold, merge, exit
and starting the helper without a computer have only run on the emulator so
far.

| Feature | State |
|---|---|
| Pairing, encrypted transport, reconnects | Works |
| Clipboard Linux ↔ Android ↔ Android (text) | Works |
| Clipboard history | Works; in memory only |
| Automatic clipboard capture on Android | Works with the shell helper; without it, by opening the app, the notification button or the share sheet |
| Call notification, answer, decline, hang up, dial | Works |
| Call audio on Linux or tablet | Works on the emulator through the shell helper; on a real phone it depends on the phone's audio hardware layer (see below) |
| Phone panel on Linux and "Phone" on a tablet: keypad, contacts, recent calls | Works |
| Key tones during a call ("press 1 for…") | Real key tones played by the phone once call control is on; otherwise sent as sound into the call (needs the call audio on the computer). Not verified against a real menu system |
| Hold, resume, second call, swap, merge into a conference | Works on the emulator from Linux and from a tablet, once call control is on. Whether a merge succeeds depends on the mobile network |
| Starting the helper without a computer | Works on the emulator (Android 16), also after a reboot |
| Role by SIM | Works |
| Discovery on the LAN (mDNS) | Works between Android devices; the Linux side is added by address if it is not found |
| Clipboard between two devices that are paired only through a third | Not relayed: pair the two with each other |
| Images and files on the clipboard, file transfer | Not implemented |
| Screen sharing, remote control | Not implemented |
| Bluetooth transport | Not implemented |
| Text messages (SMS): conversations, reading, sending, notice of new ones, reply from the notification | Works on the emulator from Linux and from a second Android device; not run on a physical phone yet |
| MMS, RCS chats, marking messages read | Not implemented |

### Desktop checks

The parts of the Linux side that depend on the desktop were checked on ten
desktops in a virtual machine (Arch Linux, December 2026, no phone
attached):

1. `androlinx status` says whether clipboard sync is available.
2. Text copied on the desktop (`wl-copy`, `xclip` on X11) appears in
   `androlinx history`.
3. `androlinx history --use 2` puts an older entry back on the desktop's
   clipboard (read back with `wl-paste`).
4. `androlinx-ui phone` opens the phone panel.
5. `androlinx-ui tray` shows its icon.

| Desktop | Version | Copy on the desktop → AndroLinx | AndroLinx → desktop clipboard | Phone panel | Tray icon |
|---|---|---|---|---|---|
| Sway | 1.12 | Yes | Yes | Layered, top right | In waybar |
| Hyprland | 0.57 | Yes | Yes | Layered, top right | In waybar |
| niri | 26.04 | Yes | Yes | Layered, top right | In waybar |
| labwc | 0.20 | Yes | Yes | Layered, top right | In waybar |
| river | 0.3 (river-classic) | Yes | Yes | Layered, top right | In waybar |
| Wayfire | 0.11 | Yes | Yes | Layered, top right | In waybar |
| KDE Plasma | 6.8 | Yes | Yes | Layered, top right | In the system tray |
| COSMIC | 1.12 | Yes | Yes | Layered, top right | In the panel |
| GNOME | 51 | No; status says so | No | Ordinary window | With the AppIndicator extension |
| Xfce on X11 | 4.20 | No; status says so | No | Ordinary window | In the panel |

river 0.5 needs a separate window manager and was not tried. Call audio
was checked with `androlinx sound-check` on PipeWire 1.6, PipeWire's
PulseAudio service and PulseAudio 17, echo cancelling included.

<p align="center">
  <img src="docs/screenshots/linux-desktops.png" width="900" alt="The phone panel on Sway, Hyprland, niri, labwc, river, Wayfire, KDE Plasma, COSMIC, GNOME and Xfce">
</p>

To check your own desktop, start the tray and run:

```sh
androlinx status | grep -i clipboard   # prints a line only when clipboard sync is unavailable
wl-copy "check"; androlinx history | head -1   # on X11: xclip -selection clipboard
androlinx-ui phone                     # the panel: in a corner on top, or an ordinary window
androlinx sound-check                  # call audio plays and records
```

### What a real phone still has to prove

Call audio uses Android's call audio interception API from a process running
as the adb shell user. The emulator supports it; a physical phone only does if
its audio hardware layer exposes the telephony streams. The app reports which
of three cases the phone is in, under "Background helper":

- **calls can be taken on your other devices**: full two-way audio;
- **heard on other devices, but you speak into this phone**: only the
  caller's voice can be captured (listen-only fallback);
- **does not expose call audio**: calls can still be controlled remotely, the
  audio stays on the phone.

The emulator's modem carries no real sound, so the tests prove that audio
frames flow in both directions at the right rate, not what they sound like.
On Linux the call runs through PipeWire's echo-cancel module with the WebRTC
processor (echo cancelling, noise suppression, automatic microphone level);
it is loaded for the duration of a call and needs `pw-cli` and the
`aec/libspa-aec-webrtc` plugin. Without PipeWire, the call goes through
PulseAudio (`pacat`) and its `module-echo-cancel`. `ANDROLINX_AUDIO=pipewire`
or `ANDROLINX_AUDIO=pulse` chooses one; `ANDROLINX_NO_EC=1` uses the plain
devices. The call card has a volume slider for the caller's voice
(`androlinx volume <percent>`). A first test on a Pixel 9 Pro (GrapheneOS)
gave intelligible but faint audio towards the computer and unusable audio
towards the caller; the processing above and a buffer on the phone were
added after it and have not been confirmed on that phone yet.

## Security

- All traffic is TLS with mutual authentication. Devices are identified by the
  fingerprint of their self-signed certificate; nothing but the pairing
  handshake is accepted from a device until the user has accepted it on both
  ends. Compare the code: it is what defeats a device in the middle.
- A paired device is fully trusted: it reads everything you copy, can place
  calls from your phone, can read the phone's contacts and call log, and can
  read and send its text messages (which often carry login codes). Pair only your own devices.
- Clipboard entries marked sensitive (Android) or carrying a password manager
  hint (Linux) are not sent. Everything else you copy is, and is kept in the
  clipboard history (in memory, not on disk) of every paired device.
- On Android the private key is in the Android Keystore; on Linux in
  `~/.local/share/androlinx/key.der` (mode 600).
- The control hooks of the app (`ControlReceiver`, starting `SyncService`) are
  restricted to adb shell and the system.

## Troubleshooting

- **The other device does not appear under "Devices".** Check that both are
  on the same network and that port 47110 is open on the computer. Add it by
  IP address ("Add" in the app, `androlinx connect <address>` on Linux).
  Guest networks and "client isolation" on an access point block devices
  from reaching each other.
- **Paired, but "offline".** Pull down on the home screen to retry at once.
  If the phone drops off whenever its screen goes dark, check "Stay
  reachable with the screen off" and that the app is allowed to run in the
  background.
- **"Helper is not running" after a reboot.** It has to be started after each
  reboot: `androlinx helper` with the phone on adb, or set up the start from
  the phone itself once.
- **Calls ring on the computer but the sound stays on the phone.** The
  helper is not running, or the phone does not expose call audio (the app
  says which under "Helper").
- **No Hold or Merge buttons.** They appear once the helper has run on the
  phone at least once.
- **No "Messages" on the other devices.** The phone has to grant the app the
  SMS permission and share its messages (Settings). If Android refuses the
  permission for an app installed outside a store, open the app's page in
  the system settings and choose "Allow restricted settings" in its menu.
- **The popup and the panel are ordinary windows.** The desktop does not
  offer `wlr-layer-shell` (GNOME, X11); they still work, and the popup is
  raised and marked urgent when a call rings.
- **Nothing is copied to or from Linux.** The desktop has to offer
  `ext-data-control-v1` or `wlr-data-control`; `androlinx status` prints
  "Clipboard sync: unavailable" otherwise. See [Desktop checks](#desktop-checks).
- **No tray icon.** The desktop needs a tray: a bar with one (waybar) on
  tiling compositors, the AppIndicator extension on GNOME.
- **No sound on the computer during calls.** Run `androlinx sound-check`: it
  says whether PipeWire or PulseAudio plays and records here.
- **The call goes quiet after a Wi-Fi change.** It comes back by itself
  within a few seconds; if the device is not back within 20 seconds, the
  audio returns to the phone.

## Development

```
linux/androlinx      daemon and command line tool (Rust)
linux/androlinx-ui   tray, popup for calls and pairing, phone panel (GTK 3 layer-shell)
android/             app for phone and tablet (Kotlin), including the shell helper
docs/PROTOCOL.md     wire protocol
docs/screenshots/    pictures used in this document
scripts/             helper start script, end-to-end test
contrib/             desktop entry, systemd user unit
```


### Testing

```sh
(cd linux && cargo test)
(cd android && ./gradlew testDebugUnitTest)
scripts/e2e-emulator.sh emulator-5554 [emulator-5556]   # phone [tablet]
```

The end-to-end script pairs a throwaway daemon with the emulators and checks
clipboard in both directions, the helper, and the call flows (ring, answer,
audio both ways, hand back, hang up, decline, dial, tablet as client). The
simulated modem sometimes drops a call that is resumed right after a hold,
so an occasional failure in the hold and merge steps is not a regression by
itself.

Emulator notes: use the `system-images;android-36;default;x86_64` image. The
`android-37.0` default image crashes its own system server whenever an app goes
to the background (`hasReadColorBufferDma` assertion in the emulator's
graphics mapper), which interrupts tests at random. Incoming calls are
simulated with `adb -s <serial> emu gsm call <number>`.

## License

AndroLinx is free software under the [GNU General Public License](LICENSE),
version 3 or (at your option) any later version. You may use, change and
share it for any purpose. If you distribute it, changed or not, you have to
pass on the complete source code under the same licence.

Contributions are welcome and are accepted under the same licence.

Third-party code keeps its own licences, listed in `NOTICE`.
