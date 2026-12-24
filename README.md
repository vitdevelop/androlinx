# AndroLinx

Answer your phone from your Linux computer. Copy something on one device and
paste it on another. Read and reply to text messages without reaching for
the phone.

If you've seen a Mac pick up an iPhone's call, this is the same idea for
Linux and Android. It works over your own Wi-Fi. You don't need an account,
a cloud service or Bluetooth.

<p>
  <img src="docs/screenshots/android-home.png" width="230" alt="Phone: home screen with paired devices">
  <img src="docs/screenshots/client-call.png" width="230" alt="Tablet: a call carried from the phone">
  <img src="docs/screenshots/linux-incoming.png" width="300" alt="Linux: incoming call popup">
</p>

**What you can do with it**

- **Calls.** When the phone rings, your computer and tablet ring too. Pick
  up wherever you are and talk through that device's microphone and speakers.
  You can also dial, put a call on hold, and join two calls together.
- **Clipboard.** Text you copy on one device can be pasted on the others.
  There's a history, in case you need something from ten minutes ago.
- **Text messages.** Read and answer the phone's SMS from the computer or
  the tablet.

An Android tablet uses the same app as the phone. It gets the same clipboard,
calls and messages as the computer does.

The names and numbers in the pictures are made up.

## Contents

- [How it fits together](#how-it-fits-together)
- [What you need](#what-you-need)
- [Install](#install)
- [First use](#first-use)
- [The helper](#the-helper)
- [Using it on Linux](#using-it-on-linux)
- [Using it on Android](#using-it-on-android)
- [Text messages (SMS)](#text-messages-sms)
- [What works today](#what-works-today)
- [Will it work on my desktop?](#will-it-work-on-my-desktop)
- [Privacy and security](#privacy-and-security)
- [When something doesn't work](#when-something-doesnt-work)
- [Command line](#command-line)
- [For developers](#for-developers)
- [License](#license)

## How it fits together

There are three pieces:

1. **The Linux program.** It runs quietly in the background and puts an icon
   in your system tray.
2. **The Android app.** You install it on your phone, and on a tablet if you
   have one.
3. **The helper.** This is a small program that comes inside the app. Android
   doesn't let normal apps touch the sound of a phone call, or see what you
   copy while they're in the background. The helper is started in a way that
   does allow it. You don't need to root the phone.

You can skip the helper at first. Pairing, contacts, messages and dialing
work without it. You'll want it for talking through the computer, and for
having copied text sent by itself.

A few words that come up later:

| Word | What it means here |
|---|---|
| Wayland, X11 | The two systems that draw windows on Linux. Most current desktops use Wayland. `echo $XDG_SESSION_TYPE` tells you which one you have. |
| Compositor | The program that manages your windows on Wayland. GNOME and KDE have one built in. Sway and Hyprland are compositors themselves. |
| Daemon | A program that runs in the background. Here it's `androlinx daemon`. The tray icon starts it for you. |
| PipeWire, PulseAudio | The programs that handle sound on Linux. Your desktop already uses one of them. |
| adb | Google's tool for talking to an Android phone from a computer. It's often packaged as `adb` or `android-tools`. |
| Wireless debugging | An Android setting that lets adb work over Wi-Fi instead of a cable. |

## What you need

**A shared network.** All devices have to be on the same Wi-Fi or home
network.

**A Linux computer** with:

- A desktop. All the common ones work, on Wayland and on X11. See
  [Will it work on my desktop?](#will-it-work-on-my-desktop)
- GTK 3 and gtk-layer-shell, two libraries used to draw the windows. The
  packages bring them along. The installer tells you if one is missing and how
  to get it.
- PipeWire or PulseAudio, for the sound of calls.
- `adb`, if you want to start the phone's helper from the computer.

**An Android phone** with Android 12 or newer, and a SIM or eSIM for calls
and text messages. A tablet doesn't need a SIM, because it uses the phone's
line.

## Install

Download the files from the
[latest release](https://github.com/vitdevelop/androlinx/releases/latest).
There's nothing to compile.

| File | What it is |
|---|---|
| `androlinx_<version>-1_amd64.deb` | Linux: Debian, Ubuntu, Mint and others |
| `androlinx-<version>-1.x86_64.rpm` | Linux: Fedora and openSUSE |
| `androlinx-<version>-1-x86_64.pkg.tar.zst` | Linux: Arch, Manjaro and others |
| `androlinx-<version>-linux-x86_64.tar.gz` | Linux: everything else, with an installer |
| `AndroLinx-<version>.apk` | The app for your phone and tablet |
| `androlinx-<version>-android.tar.gz` | The same app with a script that installs it from a computer |
| `SHA256SUMS` | Checksums, if you want to verify the downloads |

### On Linux

Pick the line for your distribution and run it in the folder with the download:

```sh
sudo apt install ./androlinx_*_amd64.deb                          # Debian, Ubuntu, Mint
sudo dnf install ./androlinx-*.x86_64.rpm                         # Fedora
sudo zypper install --allow-unsigned-rpm ./androlinx-*.x86_64.rpm # openSUSE
sudo pacman -U ./androlinx-*-x86_64.pkg.tar.zst                   # Arch, Manjaro
```

Then open **AndroLinx** from your application menu, or run `androlinx-ui tray`.

You need a 64-bit Intel or AMD computer with Debian 12, Ubuntu 22.04 or newer,
or an up-to-date Fedora, openSUSE Tumbleweed or Arch. On anything else,
[build it yourself](#building).

On Arch, `adb` isn't installed along with it. If you want to start the phone's
helper from the computer, install `android-tools`.

To start AndroLinx when you log in:

```sh
mkdir -p ~/.config/autostart
cp /usr/share/applications/androlinx.desktop ~/.config/autostart/
```

To remove it, use your package manager, for example `sudo apt remove androlinx`.
Your pairings stay in `~/.local/share/androlinx`. Delete that folder if you
don't need them any more.

**Did you use `install.sh` before?** Remove the old copy first. Otherwise it
keeps starting instead of the new one:

```sh
rm ~/.local/bin/androlinx ~/.local/bin/androlinx-ui ~/.local/share/applications/androlinx.desktop
```

Don't use the `uninstall.sh` of version 0.3.0 or older for this. It deletes your
pairings along with the program.

#### Without a package

The `.tar.gz` works on other distributions too, as long as they aren't much
older than the ones above:

```sh
tar xzf androlinx-*-linux-x86_64.tar.gz
cd androlinx-*-linux-x86_64
./install.sh
androlinx-ui tray
```

This installs into `~/.local`, so it doesn't need `sudo`. Use
`./install.sh --autostart` if you want AndroLinx to start when you log in. To
install it for everyone on the computer, run
`sudo PREFIX=/usr/local ./install.sh`.

If the terminal says `androlinx-ui: command not found`, log out and back in. If
that doesn't help, add `~/.local/bin` to your `PATH`.

To remove it, run `./uninstall.sh` from the same folder. Add `--purge` to
delete your pairings as well.

#### If you have a firewall

Let the other devices in. These are the commands for the two common ones:

```sh
sudo ufw allow 47110/tcp && sudo ufw allow 5353/udp      # Ubuntu and others with ufw

sudo firewall-cmd --permanent --add-port=47110/tcp --add-port=5353/udp   # Fedora, openSUSE
sudo firewall-cmd --reload
```

The first port carries everything. The second lets the devices find each
other.

### On the phone or tablet

Copy `AndroLinx-<version>.apk` to the device and open it. Android asks once
whether you want to allow installing from there.

You can also do it from a computer with `adb`. This starts the helper for you
too:

```sh
tar xzf androlinx-*-android.tar.gz
cd androlinx-*-android
./install-android.sh
```

### Updating

Your pairings stay as they are. It's best to update all your devices at about
the same time.

**On Linux,** download the new version and install it the same way as the first
time. Then restart AndroLinx, or the old version keeps running: choose "Quit" in
the tray menu and run `androlinx-ui tray`. If you use the systemd service, run
`systemctl --user restart androlinx` as well.

**On Android,** open the new `.apk` and install it over the old one. Then start
the [helper](#the-helper) again, so that it's the new one too. Run
`androlinx helper --restart` with the phone plugged in, or reboot the phone if
it starts the helper by itself.

## First use

1. **Start it on the computer.** Open **AndroLinx** from your application
   menu, or run `androlinx-ui tray`. An icon appears in the tray.
2. **Open the app on the phone.** Allow the permissions it asks for:
   notifications, phone, contacts, call log, text messages and microphone.
   If you see "Allow running in the background", tap that too.
3. **Pair the two.** The computer shows up under "Devices" on the phone. Tap
   **Pair**. Both screens show a six digit code. If the codes match, accept
   on both. If the computer isn't in the list, tap **Add** and type its IP
   address.
4. **Start the helper.** The [next section](#the-helper) shows how.
5. **Add your tablet,** if you have one. Install the app there and pair it
   with the phone in the same way. Pair it with the computer as well if you
   want the clipboard to work between those two.

<p>
  <img src="docs/screenshots/android-pairing.png" width="230" alt="Phone: pairing request with code">
  <img src="docs/screenshots/linux-pairing.png" width="300" alt="Linux: pairing request with the same code">
</p>

## The helper

The helper lets you talk through your other devices and sends copied text
by itself. It has to be started again each time the phone reboots. There are
two ways to do that, and you only need one.

Both use Android's developer options. If you've never turned those on, open
the phone's Settings, go to "About phone" and tap "Build number" seven
times.

### From the computer

Turn on USB debugging in the developer options, plug the phone in, and run:

```sh
androlinx helper
```

The phone asks whether to trust this computer. After that you can unplug the
cable, and the helper keeps running. The tray also starts it for you if the
phone is plugged in when the tray starts.

### From the phone, without a computer

You set this up once. Afterwards the app starts the helper by itself, even
after a reboot.

<p>
  <img src="docs/screenshots/android-helper-setup.png" width="230" alt="Helper setup steps in the app">
</p>

1. Connect the phone to Wi-Fi and turn on Wireless debugging in the developer
   options.
2. In AndroLinx, tap "Set up on this device" on the home screen. If you don't
   see it, the helper is already running. You can still set this up under
   Settings › Helper › "Set up starting from this device".
3. Tap "Open Developer options". AndroLinx shows a notification called "Set
   up the helper". If Android asks to allow notifications, allow them and tap
   the button again.
4. Open Wireless debugging and tap "Pair device with pairing code". You'll
   see a six digit code.
5. **Keep that window open.** Pull down your notifications, tap "Enter code"
   on the AndroLinx one, and type the code there.

Step 5 looks odd, but there's a reason for it. Android closes the code window
as soon as you leave Settings, so you can't switch to the app to type it.

If it doesn't work:

- **The notification still says "Set up the helper".** The app didn't notice
  the code window. Type the port and the code together, for example
  `37123 123456`. Take the port from the code window. The one on the Wireless
  debugging page is a different port.
- **It says "Pairing failed".** The window was closed or the code changed.
  Open it again and use the new code.
- **There's no notification.** Check that notifications are on for AndroLinx,
  including the "Helper setup" category.

If you turn Wireless debugging off later, that's fine. The app switches it on
for a few seconds when it needs it, then off again. Android only allows this
on a Wi-Fi network where you ticked "Always allow on this network".

### Without the helper

You can still answer and dial from your other devices, but you'll hear and
speak on the phone itself. Copied text isn't sent by itself. To send it, open
the app, tap "Send clipboard", or share the text to "Send to my devices".

## Using it on Linux

### The tray icon

Click the tray icon to open the phone panel, and click it again to close it.
While you're in a call on this computer, a click hides the call instead, and
the next click brings it back. Right click for the menu, which has the phone
panel, your devices, the clipboard history and "Restart phone helper".

The icon's colour tells you what's going on:

| Colour | Meaning |
|---|---|
| Green | A device is connected |
| Grey | Nothing is connected |
| Red | A call is ringing |
| Amber | You're in a call |

### The phone panel

<p>
  <img src="docs/screenshots/linux-panel-recents.png" width="270" alt="Linux panel: recent calls and messages">
  <img src="docs/screenshots/linux-panel-search.png" width="270" alt="Linux panel: searching for a person">
  <img src="docs/screenshots/linux-panel-light.png" width="270" alt="Linux panel: light version">
</p>

The quickest way to call someone is to open the panel, type a few letters of
their name and press Enter. The line under the field always tells you what
Enter will do, so you won't call the wrong person by accident. Use the arrow
keys to pick another result.

The same field also finds messages and things you've copied. If you type a
number, you can call it or write to it.

The tabs at the bottom hold your recent calls and messages, your
conversations, your contacts and the clipboard. Each person has a button to
write to them and one to call them.

<p>
  <img src="docs/screenshots/linux-panel-contacts.png" width="270" alt="Linux panel: contacts">
  <img src="docs/screenshots/linux-panel-clipboard.png" width="270" alt="Linux panel: clipboard history">
  <img src="docs/screenshots/linux-panel-keypad.png" width="270" alt="Linux panel: keypad">
</p>

If you prefer a keypad, click the dots next to the field.

A few keys that help:

| Key | What it does |
|---|---|
| Up, Down, Enter | Pick a line and use it |
| Ctrl+1 to Ctrl+4 | Switch between the tabs |
| Escape | Go back, clear the field, or close the panel |

If you'd like a keyboard shortcut for the panel, bind one to
`androlinx-ui phone`.

The windows are dark or light, depending on what your desktop is set to.

### Calls

When the phone rings, a small popup appears.

<p>
  <img src="docs/screenshots/linux-incoming.png" width="300" alt="Linux: incoming call">
  <img src="docs/screenshots/linux-call.png" width="300" alt="Linux: call in progress">
  <img src="docs/screenshots/linux-two-calls.png" width="300" alt="Linux: two calls, one on hold">
</p>

- **Answer here** picks up, and you talk through the computer.
- **Ignore** puts the popup away. The phone keeps ringing.
- **To phone** moves the conversation to the phone. **Talk here** brings it
  back to the computer.
- **Keypad** sends tones, for menus like "press 1 for support".
- **Swap** and **Join calls** appear when you have two calls.
- The slider changes how loud the caller is.

The popup ignores clicks for a moment after it appears or changes. That way you
don't pick up a call by accident when it opens right where you were about to
click.

**If the call is in your way,** click **Hide**, or click the tray icon. The call
carries on, and the tray icon stays amber. Click the icon to bring the call
back.

You can also click the small arrow next to Hide. That folds the call into a
narrow strip, so you can still see the time and hang up:

<p>
  <img src="docs/screenshots/linux-call-small.png" width="300" alt="Linux: the call folded into a small strip">
</p>

Both buttons are there too when you call someone from the phone panel. The panel
closes when you use them.

You can walk around during a call. If the phone moves from one Wi-Fi access
point to another, the sound comes back within a few seconds, and the popup
shows how long it will wait. If the connection stays away for 20 seconds, the
call goes back to the phone so you can carry on there.

<p>
  <img src="docs/screenshots/linux-reconnecting.png" width="300" alt="Linux: waiting for the phone to reconnect">
</p>

### Clipboard

Copy and paste as you normally do. Text you copy goes to your other devices,
and theirs comes to you.

The Clipboard tab of the panel keeps the last 50 texts, and so does "Clipboard
history" in the tray menu. Pick one to copy it again. The history is only kept
in memory, so it's gone when AndroLinx stops.

## Using it on Android

<p>
  <img src="docs/screenshots/android-home.png" width="230" alt="Phone: home">
  <img src="docs/screenshots/client-home.png" width="230" alt="Tablet: home">
  <img src="docs/screenshots/android-settings.png" width="230" alt="Settings">
</p>

The app checks whether the device has a SIM. If it does, the device shares its
calls with the others. If it doesn't, like most tablets, it uses the phone's
line instead. You can turn sharing off in Settings.

The home screen shows your devices and anything that needs your attention.
Pull down to look for devices again.

### Calls on a tablet or a second phone

"Phone" has a keypad, the phone's contacts and its recent calls. Hold 0 to
type a +.

<p>
  <img src="docs/screenshots/client-keypad.png" width="200" alt="Keypad">
  <img src="docs/screenshots/client-contacts.png" width="200" alt="The phone's contacts">
  <img src="docs/screenshots/client-recents.png" width="200" alt="The phone's recent calls">
</p>

When you answer or place a call, you get a normal call screen with mute,
keypad, speaker, hold and so on. You can also hang up, mute and hold from the
notification.

<p>
  <img src="docs/screenshots/client-incoming.png" width="200" alt="Incoming call over another screen">
  <img src="docs/screenshots/client-ringing.png" width="200" alt="Incoming call: Decline or Answer">
  <img src="docs/screenshots/client-call.png" width="200" alt="Call screen">
  <img src="docs/screenshots/client-call-keypad.png" width="200" alt="Keypad during a call">
</p>

<p>
  <img src="docs/screenshots/tablet-call-landscape.png" width="520" alt="Call screen on a tablet in landscape">
  <img src="docs/screenshots/client-notification.png" width="200" alt="Call notification">
</p>

Hold and Merge show up after the helper has run on the phone once. They need
a permission that only the helper can turn on, and it stays on from then on.

### Clipboard

With the helper running, text you copy is sent by itself. Without it, tap
"Send clipboard" in the app or in its notification.

<p>
  <img src="docs/screenshots/android-clipboard.png" width="230" alt="Clipboard history">
</p>

"Clipboard history" shows what was copied and on which device. Tap an entry to
copy it again. As on Linux, it holds 50 texts and is gone when the app stops.

Passwords copied from a password manager are normally marked as sensitive.
Those are never sent or listed.

### Battery

When an Android phone sleeps, it stops answering on the network. That can
happen less than a minute after the screen goes off. To let calls reach your
other devices, the app keeps the phone awake in the background, and that uses
some battery.

You decide when it does this, in Settings under "Stay reachable with the
screen off":

- **While a paired device is connected** (on by default). It stops five
  minutes after the last device disconnects.
- **While charging** (on by default).
- **Always.**

If you turn all three off, AndroLinx only works while the screen is on.

### Closing the app

"Exit AndroLinx" in Settings stops everything on that device, and so does
"Exit" in the notification. It stays closed, even after a reboot, until you
open it again.

## Text messages (SMS)

Your messages stay on the phone. The other devices ask the phone for them when
you look, and send new ones through it. You don't have to change the
messaging app you use now.

### On the phone

Tap **Grant** on the "Permissions needed" card and allow SMS. If you'd rather
keep your messages on the phone, turn off "Share this phone's text messages"
in Settings.

<p>
  <img src="docs/screenshots/android-sms-permission.png" width="230" alt="Phone: the app asks for the SMS permission">
  <img src="docs/screenshots/android-settings.png" width="230" alt="Phone: Share this phone's text messages in Settings">
</p>

### On a tablet or a second phone

Open **Messages** on the home screen. Tap a conversation to read and answer
it, or "New" to write to someone else.

<p>
  <img src="docs/screenshots/client-home.png" width="200" alt="Tablet: home with the Messages tile">
  <img src="docs/screenshots/client-messages.png" width="200" alt="Tablet: conversations">
  <img src="docs/screenshots/client-thread.png" width="200" alt="Tablet: one conversation">
</p>

New messages show up as notifications, and you can reply right there.

<p>
  <img src="docs/screenshots/client-message-notification.png" width="200" alt="Tablet: notification of a new message">
  <img src="docs/screenshots/client-message-reply.png" width="200" alt="Tablet: answering from the notification">
</p>

### On Linux

A new message pops up in the corner, and you can answer it right there. If
several people write at once, you get one list instead of a pile of popups.
Nothing you're typing elsewhere ends up in the popup. It only takes the
keyboard after you click its reply field.

<p>
  <img src="docs/screenshots/linux-message.png" width="300" alt="Linux: a new message with a reply field">
  <img src="docs/screenshots/linux-messages-card.png" width="300" alt="Linux: messages from several people in one card">
</p>

Your conversations are in the **Messages** tab of the phone panel. To start a
new one, open that tab, type a number or a name and press Enter.

<p>
  <img src="docs/screenshots/linux-panel-messages.png" width="270" alt="Linux panel: conversations">
  <img src="docs/screenshots/linux-panel-thread.png" width="270" alt="Linux panel: one conversation">
</p>

If you leave a conversation in the middle of a reply, the text is still there
when you come back.

A message that arrives while the panel is open stays marked as new until you
move the mouse over the panel or press a key there. So you won't miss one that
came while you were away from the computer.

It works in a terminal too. A `*` means there are unread messages, and a `>`
means the last message was yours.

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

### Good to know

- Only plain SMS works. Picture messages, group messages (MMS) and RCS chats
  don't.
- Reading a message on another device doesn't mark it as read on the phone.
- If a message can't be sent, you're told why, and the text is kept. "Perhaps
  not sent" means the phone didn't answer in time. Have a look on the phone
  before you send it again.
- With two phones, the panel on Linux shows the conversations of both. The top
  of a conversation says which phone it's on, and replies and calls from there
  go through that phone. Contacts and recent calls come from only one of the
  two, and calls you start there go through it as well.

## What works today

AndroLinx is young, so here is how far each part has been tested.

**Used on real devices** (a phone and a tablet): pairing, the clipboard,
contacts, recent calls, dialing, the helper, and talking through another
device.

**Tested only on Android emulators so far:** text messages, the hold and merge
buttons, exiting the app, and starting the helper without a computer.

**Depends on your phone or carrier:**

- **The sound of calls.** Every phone model handles call sound a little
  differently, and some won't let the helper reach it. Settings › Helper in
  the app tells you what yours allows:

  | The app says | What it means |
  |---|---|
  | "Calls can be taken on your other devices" | You can listen and talk there |
  | "Calls can be heard on your other devices, but you speak into this phone" | You can listen there, but have to talk into the phone |
  | "This phone does not expose call audio" | You can answer and dial there, but have to talk on the phone |

  In the first test on a real phone, the caller was hard to hear on the
  computer, and heard mostly noise themselves. The sound has been reworked
  since then. If you try AndroLinx on another phone, please
  [open an issue](https://github.com/vitdevelop/androlinx/issues) and say how
  it went.
- **Joining two calls.** Your carrier has to support it.
- **Tones in phone menus** ("press 1 for…"). They're sent, but haven't been
  tried against a real phone menu yet.

**Not there yet:**

- Copying images or files, and sending files
- Sharing the screen or controlling the phone remotely
- Picture messages (MMS) and RCS chats
- A connection over Bluetooth
- Passing the clipboard along. If your tablet and computer are both paired
  with the phone but not with each other, they don't share a clipboard. Pair
  them and they will.

## Will it work on my desktop?

Yes, most likely. Calls, messages and the clipboard work on all the desktops
below. What differs is how the windows look and where the tray icon goes.

These ten were tried in a virtual machine with Arch Linux, in December 2026:

| Desktop | Version | Clipboard | Popup and panel | Tray icon |
|---|---|---|---|---|
| KDE Plasma | 6.8 | Yes | In a corner, on top | Yes |
| COSMIC | 1.12 | Yes | In a corner, on top | Yes |
| GNOME | 51 | Yes, needs Xwayland | Popup in a corner, panel is a normal window | With the AppIndicator extension |
| Xfce (X11) | 4.20 | Yes | Popup in a corner, panel is a normal window | Yes |
| Sway | 1.12 | Yes | In a corner, on top | In a bar such as waybar |
| Hyprland | 0.57 | Yes | In a corner, on top | In a bar such as waybar |
| niri | 26.04 | Yes | In a corner, on top | In a bar such as waybar |
| labwc | 0.20 | Yes | In a corner, on top | In a bar such as waybar |
| river | 0.3 (river-classic) | Yes | In a corner, on top | In a bar such as waybar |
| Wayfire | 0.11 | Yes | In a corner, on top | In a bar such as waybar |

<p align="center">
  <img src="docs/screenshots/linux-desktops.png" width="900" alt="The phone panel on Sway, Hyprland, niri, labwc, river, Wayfire, KDE Plasma, COSMIC, GNOME and Xfce">
</p>

**Why does GNOME differ?** On Wayland, a program can't watch the clipboard in
the background or keep a window on top unless the desktop offers an extension
for it. AndroLinx uses `ext-data-control-v1` or `wlr-data-control` for the
clipboard, and `wlr-layer-shell` for the windows. GNOME has neither. For the
clipboard and the popup, AndroLinx goes through Xwayland there, the part of
GNOME that runs older X11 programs. It's normally installed already.

Other Wayland desktops that have these extensions should work too.

If your desktop isn't in the table, start AndroLinx and try this:

```sh
androlinx status            # says so if the clipboard isn't available
androlinx-ui phone          # opens the phone panel
androlinx sound-check       # checks that the sound of calls works
```

## Privacy and security

- **Your data stays on your network.** The devices talk to each other
  directly, and there's no server in between. Everything they send is
  encrypted.
- **Always compare the pairing code.** If the codes match, you're connected to
  your own device. If they don't, someone else may be in the middle, so
  decline.
- **Only pair devices you own.** A paired device can see everything you copy,
  make calls from your phone, and read your contacts, recent calls and text
  messages. Text messages often contain login codes.
- **Passwords marked as sensitive aren't sent.** Password managers usually do
  this. Everything else you copy is sent, and stays in the clipboard history
  of your paired devices until AndroLinx stops there.

For those who want the details: connections use TLS, and both sides prove who
they are with their own certificate. Until you've accepted a device on both
ends, it can't do anything except ask to pair. The computer keeps its private
key in `~/.local/share/androlinx/key.der`, readable only by you. Android keeps
its key in the Android Keystore.

## When something doesn't work

**The devices don't see each other.** Check that they're on the same Wi-Fi and
that the [firewall](#if-you-have-a-firewall) lets them through. Guest networks often keep
devices apart on purpose. You can also connect by IP address, with **Add** in
the app or `androlinx connect <address>` on Linux.

**A paired device is shown as offline.** Pull down on the home screen to try
again. If this happens each time the phone's screen turns off, look at the
[battery settings](#battery) and allow the app to run in the background.

**The helper isn't running.** It stops when the phone reboots. Run
`androlinx helper` with the phone plugged in, or
[set the phone up](#from-the-phone-without-a-computer) to start it by itself.

**My computer rings, but the sound stays on the phone.** Either the helper
isn't running, or your phone doesn't give access to the sound of calls.
Settings › Helper in the app tells you which.

**There's no sound on the computer during a call.** Run
`androlinx sound-check`. It plays silence, listens to the microphone for a few
seconds, and tells you what's missing. Nothing is saved.

**The call went quiet when I changed Wi-Fi.** Give it a few seconds. If the
connection doesn't come back within 20 seconds, the call returns to the phone.

**I don't see Hold or Merge.** Start the helper on the phone once and they'll
appear.

**I don't see Messages.** Allow SMS for the app on the phone, and check that
"Share this phone's text messages" is on. Android sometimes blocks this
permission for apps that don't come from a store. In that case, open the app's
page in Android's settings and choose "Allow restricted settings" from its
menu.

**The clipboard doesn't work on Linux.** Run `androlinx status`. If it says
"Clipboard sync: unavailable", the reason is in the brackets after it:

- *There is no Xwayland* (GNOME): install Xwayland and start AndroLinx again.
- *The Wayland desktop cannot be reached*: AndroLinx runs as a service and
  doesn't know about your desktop. Run
  `systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XAUTHORITY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE`
  and then `systemctl --user restart androlinx`. The comment in
  `contrib/androlinx.service` shows how to do this at every login.

Until then, use "Send my clipboard" in the Clipboard tab of the panel.

**There's no tray icon.** GNOME needs the AppIndicator extension. On Sway,
Hyprland and similar, you need a bar with a tray, such as waybar.

**The popup opens in the middle of the screen and takes the keyboard.** That
happens on GNOME when Xwayland is missing. Install it and start AndroLinx
again.

Still stuck? [Open an issue](https://github.com/vitdevelop/androlinx/issues)
and mention which desktop and phone you have. Take out names and phone numbers
before you paste any output.

## Command line

Everything in the tray and the panel can be done from a terminal as well,
which is handy for scripts and keyboard shortcuts.

```
Starting
  androlinx-ui tray                  the tray icon (also starts the daemon and the helper)
  androlinx-ui phone                 the phone panel (add contacts, messages, clipboard or
                                     keypad to open it there)
  androlinx helper [serial]          start the helper on a phone connected with adb
  androlinx helper --restart         start it again
  androlinx daemon                   only the background program, without the tray

Devices
  androlinx status                   your devices and calls (add --json for scripts)
  androlinx watch                    print every change as a line of JSON
  androlinx connect <address>        connect to a device by IP address
  androlinx pair <device>            accept a pairing request (--reject to decline)
  androlinx forget <device>          unpair

Calls
  androlinx dial <number>            call and talk here (--no-audio to talk on the phone)
  androlinx answer | reject | hangup
  androlinx hold | resume            with two calls, resume swaps them
  androlinx merge                    join two calls
  androlinx audio on|off             talk here / on the phone
  androlinx mute on|off
  androlinx volume <percent>         how loud the caller is (100 is unchanged)
  androlinx dtmf <digits>            send key tones, for menus like "press 1"
  androlinx popup hide|show          put the call popup away / bring it back
  androlinx contacts [text]          the phone's contacts
  androlinx log                      recent calls

Text messages
  androlinx sms                      your conversations
  androlinx sms <number|name>        read one
  androlinx sms <number> <text>      send a message

Clipboard
  androlinx clip <text>              copy text to all devices
  androlinx history                  what was copied, newest first
  androlinx history --use <n>        copy entry n again
  androlinx history --clear          forget all of it

Checking
  androlinx sound-check              does the sound of calls work here? (--seconds <n>, default 3)
```

Add `--help` to any `androlinx` command to see its options.

If you don't want a tray icon, you can run the background program on its own
with `androlinx daemon`, or as a systemd service. The packages bring the service
along: `systemctl --user enable --now androlinx` starts it. Otherwise, use
`contrib/androlinx.service`. The program takes these options:

| Option | What it does |
|---|---|
| `--name <name>` | The name your other devices see. Normally the computer's name. |
| `--port <port>` | The network port. Normally 47110. |
| `--data-dir <dir>` | Where the pairings are kept. |
| `--no-ui` | No popups for calls and pairing. |
| `--no-clipboard` | Leave the clipboard alone. |
| `--no-mdns` | Don't look for devices on the network. |

A few settings are read from environment variables:

| Variable | What it does |
|---|---|
| `ANDROLINX_AUDIO=pipewire` or `pulse` | Choose the sound system. Normally AndroLinx picks the one your desktop uses. |
| `ANDROLINX_NO_EC=1` | Turn off echo and noise removal. |
| `ANDROLINX_THEME=dark` or `light` | Choose how the windows look. Normally they follow your desktop. |
| `ANDROLINX_SOCK=<path>` | Use another control socket, to run a second copy. |
| `RUST_LOG=debug` | Write more to the log. |

## For developers

You're welcome to look around, change things and send a pull request. The
Linux side is written in Rust and the app in Kotlin.

```
linux/androlinx      background program and command line tool (Rust)
linux/androlinx-ui   tray icon, popup and phone panel (Rust, GTK 3)
android/             the app for phone and tablet, and the helper (Kotlin)
packaging/           install and uninstall scripts for the packages
scripts/             building packages, releasing, testing
contrib/             application menu entry, systemd service
docs/PROTOCOL.md     how the devices talk to each other
```

### Building

For Linux you need the stable [Rust toolchain](https://rustup.rs), plus the
development packages of GTK 3 and gtk-layer-shell (`libgtk-3-dev` and
`libgtk-layer-shell-dev` on Debian and Ubuntu).

```sh
cd linux
cargo build --release
install -Dm755 target/release/androlinx target/release/androlinx-ui -t ~/.local/bin
install -Dm644 ../contrib/androlinx.desktop -t ~/.local/share/applications
```

For the app you need JDK 17 and the Android SDK (platform 35).

```sh
cd android
./gradlew assembleRelease
adb install app/build/outputs/apk/release/app-release.apk
```

An app you build yourself is signed with your own debug key. Android won't
install it over one from the releases page, or the other way round. You'd have
to uninstall the old one first, and pair again.

`scripts/package.sh` builds both sides and puts the finished packages in
`dist/`. The `.deb`, `.rpm` and Arch packages need
[nfpm](https://nfpm.goreleaser.com) and are left out without it.
`packaging/nfpm.yaml` says what goes into them.

### Testing

```sh
(cd linux && cargo test)
(cd android && ./gradlew testDebugUnitTest)
scripts/e2e-emulator.sh emulator-5554 [emulator-5556]   # phone [tablet]
```

The last one runs the whole thing against an Android emulator. It pairs,
copies text both ways, starts the helper, and goes through calls from ringing
to hanging up.

`scripts/test-packages.sh` tries the packages in `dist/`. It installs each one on
its own distribution in a Docker container, starts AndroLinx there and removes it
again.

Some tips for the emulator:

- Use the `system-images;android-36;default;x86_64` emulator image. The
  `android-37.0` one crashes at random, which breaks the tests.
- To fake an incoming call, run `adb -s <serial> emu gsm call <number>`.
- The emulator sometimes drops a call the moment you answer, hold or merge it,
  even without AndroLinx. When that happens on answering, the test rings again
  by itself. If a hold or merge step fails, restart the emulator and run the
  test again before you go looking for a bug.
- The emulator's calls have no real sound. The tests can tell that sound data
  arrives, but not what it sounds like.

### How call sound works

The helper runs as Android's `shell` user, the same one `adb` uses. That user
is allowed to use the system's call audio interception, which normal apps
can't. The helper passes the sound to the app on the same phone, and the app
sends it on to the computer or tablet. The two share a random secret, so no
other app can use the helper.

On Linux, the sound goes through PipeWire (`pw-cat`) or PulseAudio (`pacat`).
Echo and background noise are removed with WebRTC's audio processing, which is
loaded when a call starts and unloaded when it ends. With PipeWire this needs
`pw-cli` and the `aec/libspa-aec-webrtc` plugin. With PulseAudio it's the
`module-echo-cancel` module. If they're missing, calls still work, just
without the clean-up.

### Making a release

```sh
scripts/bump-version.sh 0.4.1
git commit -am "Release 0.4.1"
git tag -a v0.4.1 -m "AndroLinx 0.4.1"
git push origin main v0.4.1
```

The first command sets the version everywhere it's needed. When the tag
arrives, GitHub builds the packages, tries them on seven distributions, and
publishes the release if that went well. It stops early if the tag and the
version in the files don't match.

## License

AndroLinx is free software under the [GNU General Public License](LICENSE),
version 3 or later. You can use it, change it and share it for any purpose. If
you pass it on, changed or not, you have to include the source code under the
same licence. Contributions are accepted under that licence too.

It also uses code from other projects, which keep their own licences. They're
listed in [NOTICE](NOTICE).
