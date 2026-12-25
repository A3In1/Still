# Try Still on Windows and Linux in virtual machines on a Mac

For the Claude Code session on the Mac, with the owner next to it. Work from this branch
(`vm-testing`); it is never merged. The scripts only read the photo folder. Everything they make is
in `~/still-vms` and in UTM.

```sh
git fetch origin vm-testing
git worktree add --detach ../still-vm-testing origin/vm-testing   # leaves the Still folder as it is
cd ../still-vm-testing/testing/vm
```

The scripts may still get fixes. Before creating each VM, run
`git fetch origin vm-testing && git checkout --detach origin/vm-testing` in `still-vm-testing`.

## What gets installed or downloaded

Ask for a yes to this list before running `utm` or `files`.

| What | Where | Download | On disk |
|---|---|---|---|
| UTM 5 (free, open source VM app) | the Mac, `/Applications` | about 0.5 GB | 1.3 GB |
| Ubuntu 24.04 image, then its desktop | Linux VM | 0.6 GB, then about 0.4 GB | about 6 GB |
| Windows 11 ISO from Microsoft | the Mac, `Downloads` | about 6 to 8 GB | same, can go afterwards |
| Windows 11 | Windows VM | | about 25 to 30 GB |
| UTM guest tools (display and network drivers) | Windows VM | 0.1 GB | small |
| ffmpeg (video thumbnails), through winget or apt | both VMs | about 0.2 GB | small |
| Still installers | both VMs | about 0.2 GB each | |

Nothing else is installed on the Mac: no Homebrew, no drivers, no admin password.

## Steps that are the owner's

1. Say yes to the list above.
2. The first time UTM opens, press **Open** on Apple's "downloaded from the internet" question, and
   **Continue** on "What's New".
3. Press **Allow** when macOS asks whether the terminal may control UTM (and, if it asks, read the
   photo folder).
4. Download Windows from Microsoft's own page and accept its terms there:
   Apple silicon <https://www.microsoft.com/en-us/software-download/windows11arm64>,
   Intel <https://www.microsoft.com/en-us/software-download/windows11> (the x64 ISO).
   Pick English and leave the file in `Downloads`.
5. In the Windows VM's window: press a key at "Press any key to boot from CD", choose **I don't have
   a product key**, pick **Windows 11 Pro**, and read and accept the licence. Windows then runs
   without activation, which is enough for a test; a licence is the owner's to decide.

Never answer those for them, and never add `AcceptEula`, a product key, or a TPM/Secure Boot bypass
to `autounattend.xml`. If Windows setup says the PC can't run Windows 11, stop and say so.

## Run it

```sh
./setup-mac.sh check      # chip, memory, free disk, VM apps already there. Changes nothing
./setup-mac.sh utm
./setup-mac.sh files
```

`check` picks the right files:

| Mac | Still for Windows | Still for Linux |
|---|---|---|
| Apple silicon | `Still_0.1.0_arm64-setup.exe` | `Still_0.1.0_arm64.deb` |
| Intel | `Still_0.1.0_x64-setup.exe` | `Still_0.1.0_amd64.deb` |

`files` needs `gh` signed in to GitHub. Without it, it says which file the owner should download in
the browser and where to put it. The installers expire from GitHub on 24 January 2027.

**Photos.** Look for a folder called Camera (or similar) in the home folder, `Pictures`, `Desktop`,
`Documents` and `Downloads`. If more than one fits, or none does, ask. The script copies up to 15
portrait and 10 landscape HEIC photos with their Live Photo clips, 10 JPEG or PNG and 3 short
videos. It never moves or edits the originals. If the folder has no iPhone HEIC photos, say so.

```sh
./setup-mac.sh linux   "/path/to/Camera"
./setup-mac.sh windows "/path/to/Camera"     # finds the ISO in Downloads, or pass its path as well
```

The Linux VM needs nobody (it has no sound): it installs the desktop, restarts once, signs in and opens Still. The
Windows VM needs step 5 and then does the rest. With less than 16 GB of memory, run one at a time.

Photos end up in **Pictures/Camera** in both VMs. Still opens on its welcome screen, where the
owner chooses that folder. The VM user is `still`, with no password.

## Check before handing over

- Linux: `utmctl exec "Still on Linux" --cmd /usr/bin/pgrep -a Still` prints a process, and
  `/var/log/still-setup.log` ends without an error.
- Windows: Still's window is open; `C:\Users\Public\still-setup.log` lists the photos, the photo
  codecs and whether ffmpeg went in.
- Leave both VMs running with Still open. Choosing the folder and testing are the owner's.

## Worth trying by hand

- **Portrait iPhone photos on Windows**: are they upright in the timeline and when opened?
- **HEIC photos on Linux**: do they open at all?
- Live Photos, videos, People, search, and deleting a copied photo.

## If something goes wrong

- **Sharper or faster graphics**: shut the VM down and, in UTM's Display settings, choose the "GPU
  Supported" card. It is off because it is still marked experimental.
- **Windows shows a black screen after the guest tools**: wait a minute, then restart the VM.
- **Start over**: delete that VM in UTM (ask first), then run the same command again.

## Take it all away

Delete both VMs in UTM, then UTM itself, `~/still-vms`, the Windows ISO and this worktree
(`git worktree remove`). Ask before deleting anything.
