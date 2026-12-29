# Rewind v2.0.7

Quick bugfix release fixing silent clip playback on 7.1 / 8-channel surround headsets, recording on hybrid laptops whose discrete GPU has no hardware video encoder, missing Save buttons in the Rewind Refresh clip editor, and Medal's top bar and sidebar locking up after closing a clip.

## Fixed
- **Silent clip playback on surround (7.1 / 8-channel) audio devices**: removed the Windows `IAudioStreamVolume` call that failed with `0x80070057` on 8-channel outputs; Rewind now applies smooth ramped volume in software across any channel count and includes 7.1 side channels (7 and 8) in the stereo clip downmix.
- **Hybrid / Optimus laptops with a no-encoder discrete GPU (e.g. NVIDIA MX330 + Intel UHD)**: fixed hardware encoder vendor matching (`VEN_xxxx`), rejected encoders that refuse the D3D11 device manager, and added automatic fallback to the secondary GPU using Windows Graphics Capture with bounded recovery (`BlindWatch`) if capture stalls. Problem Reports now list all GPUs and their monitors on multi-GPU PCs.
- **Rewind Refresh clip editor missing Save buttons**: restored the clip rectangle after drawing the editor timeline so **Save as Copy**, **Save & Replace**, **Copy Video**, **Export**, and **Delete** always stay visible at the bottom.
- **Medal top bar & left sidebar becoming unclickable**: closing a clip modal now clears pending discard/replace confirmation flags, and top-bar/sidebar blocking only applies while a clip modal is actually open.

## Good to know
- The surround playback and hybrid-GPU fallback fixes are verified by automated tests; if you are on an 8-channel headset or a dual-GPU laptop and still see an issue, please share **Settings → Info → Copy Problem Report** on Discord or GitHub.
- Windows may show a SmartScreen warning because Rewind is unsigned.

## Install
Download and run **`Rewind-Setup-x64.exe`**. Silent install: `Rewind-Setup-x64.exe --silent`. Checksums are in `.sha256` and `.md5`.
