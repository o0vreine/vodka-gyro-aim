# GyroAim for Vodka Continued / VODKA / larp

Gyro aiming with a DualSense, DualSense Edge or DualShock 4 in GTA VI (Xbox Series build) running under
Vodka Continued, VODKA or larp. A mod DLL: put `GyroAim.dll` in the `mods` folder beside
`vodka-continued.exe` (or `vodka.exe`).

While you aim, turning the controller turns the camera. The right stick keeps working alongside it.

## How it works

The mod reads the controller's motion sensors through its own HID handle (the runner keeps reading the
controller as before) and, while you aim, sends the rotation as relative mouse movement. The runner's native 1:1
mouse look adds that to the game's camera, scaled by zoom, exactly as it does a real mouse. Nothing in the
runner or the game is patched, so it survives runner updates.

Requirements, all defaults: `bindings.ini` active with `NativeAim = 1`.

"Aiming" means L2 is held and, on game build 1.0.2.1, the game's own reticle state says you are aiming
(so L2 as the brake in a car does nothing). On other builds it is L2 alone.

## Switching it off and on in game

Press the **microphone mute button** on a DualSense, or **F11** on the keyboard. A high beep means on, a
low beep off. `ToggleButton` (`mute`, `ps`, `none`) and `ToggleKey` (`F1` to `F12`, `none`) change which.

## Settings

`GyroAim.ini` is written beside the DLL on first run. Saved changes apply within a second, also in game.

| Key | Default | Meaning |
| --- | --- | --- |
| `Enabled` | `1` | on or off when the game starts |
| `ToggleButton`, `ToggleKey`, `ToggleSound` | `mute`, `F11`, `1` | the in-game switch |
| `Activate` | `aim` | `aim`, `l2` (whenever L2 is held) or `always` |
| `Sensitivity` | `1.5` | camera turn per controller turn for slow movement. 0.1 to 8 |
| `FastSensitivity` | `3.0` | the same for fast movement |
| `FastFrom`, `FastAt` | `15`, `90` | controller speed (degrees/s) where the blend from slow to fast starts and ends |
| `VerticalScale` | `0.8` | up/down compared with left/right |
| `SmoothBelow`, `SmoothMs` | `4`, `100` | movement slower than this (degrees/s) is averaged over this long: hides hand shake without delaying real turns |
| `SteadyBelow` | `1.0` | movement slower than this (degrees/s) is scaled down, so the crosshair rests when you hold still |
| `InvertX`, `InvertY` | `0` | swap left/right, up/down |
| `YawAxis` | `player` | `player` (real-world vertical), `yaw` (controller's up axis) or `roll` (steering-wheel tilt) |
| `L2Threshold` | `0.12` | how far L2 must be pressed, 0.02 to 1 |

If it is hard to hold on a target: raise `SmoothBelow` (6 to 8) or lower `Sensitivity`. If small
corrections feel ignored: lower `SteadyBelow`. If turning around takes too much wrist: raise
`FastSensitivity`.

The mod reads `AimSensitivity` and `InvertY` from the runner's `bindings.ini`, so changing the mouse
sensitivity does not change the gyro's.

`GyroAim.log` beside the DLL says what the mod found: the controller, the game build, the first few times
aiming switched the gyro on.

## Tested with

- Vodka Continued 1.1.0 Beta 2 and VODKA 0.6.1, DualSense over USB, game build 1.0.2.1, on one PC.
- Bluetooth and DualShock 4 are implemented but not tested on real hardware.

## Known limits

- With `Prompts = auto` in `bindings.ini`, fast gyro turns can flick the button prompts to keyboard icons
  for a moment, because the runner sees mouse movement. `Prompts = playstation` keeps them fixed.
- The gyro's zero offset is measured whenever the controller lies still for half a second (it does at
  start, on a desk). Until then the camera can drift slowly while you aim.
- Steam Input, DS4Windows and similar tools that hide the controller also hide it from this mod.
- Only the first Sony controller found is read.

## Build and check

```
cargo build --release                         # target\release\GyroAim.dll
cargo test
cargo run --release --example probe 3         # prints what the connected controller's sensors read
cargo run --release --example inject_check    # checks SendInput moves arrive as raw input unchanged
```

## Credits

Sensor report layouts: Linux `hid-playstation.c`. Player-space gyro math and the reticle addresses:
larpcity/larp PR #2759. Smoothing and tightening: JoyShockMapper / GyroWiki. Pause flags: VODKA `mouselook.rs` (from Darner). GPL-3.0-or-later.
