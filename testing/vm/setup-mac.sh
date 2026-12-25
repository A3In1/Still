#!/bin/bash
# Puts Still in a Linux and a Windows virtual machine on this Mac. See RUNBOOK.md.
#
#   setup-mac.sh check                          what this Mac has; changes nothing
#   setup-mac.sh utm                            install the VM app (UTM)
#   setup-mac.sh files                          download the installers, Ubuntu and the guest tools
#   setup-mac.sh linux   PHOTO_FOLDER           build and start the Linux VM
#   setup-mac.sh fix-linux PHOTO_FOLDER         repair a Linux VM that stopped at "ubuntu login:"
#   setup-mac.sh windows PHOTO_FOLDER [ISO]     build and start the Windows VM
#
# Everything it makes goes in ~/still-vms and in UTM. PHOTO_FOLDER is only read, never changed.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${STILL_VMS:-$HOME/still-vms}
run=${STILL_RUN:-51749891878} # the GitHub Actions run that built the installers from main
linux_run=${STILL_LINUX_RUN:-51760211728} # the same Linux installers without the AppImage, a smaller download
repo=A3In1/Still

if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
  arch=arm64 qemu=aarch64 ubuntu=arm64 winarch=arm64 isoglob='Win11*[Aa]rm64*.iso'
else
  arch=x64 qemu=x86_64 ubuntu=amd64 winarch=amd64 isoglob='Win11*x64*.iso'
fi
gb() { echo $(($1 / 1073741824)); }
ram=$(gb "$(sysctl -n hw.memsize)")
if [ "$ram" -ge 32 ]; then vm_ram=8192; elif [ "$ram" -ge 16 ]; then vm_ram=6144; else vm_ram=4096; fi
hv=${STILL_HYPERVISOR:-true} disc=${STILL_DISC:-VirtIO} # only the rehearsal changes these
vm_cpus=$(($(sysctl -n hw.ncpu) / 2)); [ "$vm_cpus" -ge 2 ] || vm_cpus=2

check() {
  local free; free=$(df -g "$HOME" | awk 'NR==2 {print $4}')
  echo "Chip:       $(sysctl -n machdep.cpu.brand_string) -> $arch installers and images"
  echo "macOS:      $(sw_vers -productVersion)"
  echo "Memory:     $ram GB (each VM gets $((vm_ram / 1024)) GB)"
  echo "Free disk:  $free GB (both VMs need about 60 GB, Linux alone about 20 GB)"
  echo "Hypervisor: $(sysctl -n kern.hv_support)"
  local found=; for app in UTM "VMware Fusion" "Parallels Desktop" VirtualBox; do
    [ -d "/Applications/$app.app" ] && found="$found $app;"; done
  echo "VM apps:   ${found:- none}"
  echo "Homebrew:   $(command -v brew || echo no)"
  echo "GitHub CLI: $(command -v gh >/dev/null && { gh auth status >/dev/null 2>&1 && echo signed in || echo not signed in; } || echo no)"
  [ "$ram" -ge 16 ] || echo "Note: with $ram GB of memory, run one VM at a time."
}

utm() {
  if [ -d /Applications/UTM.app ]; then echo "UTM is already installed"; return; fi
  if command -v brew >/dev/null; then brew install --cask utm; return; fi
  mkdir -p "$work/files"
  curl -fL --retry 3 -o "$work/files/UTM.dmg" https://github.com/utmapp/UTM/releases/latest/download/UTM.dmg
  local mount; mount=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -mountpoint "$mount" "$work/files/UTM.dmg"
  cp -R "$mount/UTM.app" /Applications/
  hdiutil detach -quiet "$mount"
}

installer() { # installer linux|windows : downloads that installer unless it is here
  local dir="$work/files/still-$1-$arch" from=$run name="still-$1-$arch"
  if [ "$1" = linux ]; then from=$linux_run name="$name-deb"; fi
  found() { find "$dir" -type f \( -name '*.deb' -o -name '*-setup.exe' \) 2>/dev/null | head -1; }
  if [ -z "$(found)" ]; then
    command -v gh >/dev/null && gh auth status >/dev/null 2>&1 || {
      echo "Sign in to GitHub in a browser, open https://github.com/$repo/actions/runs/$from,"
      echo "download $name and unzip it into $dir, then run this again."; exit 1; }
    "$here/get-artifact.sh" "$repo" "$from" "$name" "$dir"
  fi
  found
}

ubuntu_image() {
  local name=noble-server-cloudimg-$ubuntu.img base=https://cloud-images.ubuntu.com/noble/current
  if [ ! -f "$work/files/$name" ]; then
    curl -fL -C - --retry 20 --retry-all-errors --retry-delay 5 --speed-limit 1000 --speed-time 30 \
      -o "$work/files/$name.part" "$base/$name" >&2
    local want got
    want=$(curl -fsSL "$base/SHA256SUMS" | awk -v n="*$name" '$2 == n {print $1}')
    got=$(shasum -a 256 "$work/files/$name.part" | cut -d' ' -f1)
    [ -n "$want" ] && [ "$want" = "$got" ] || {
      rm -f "$work/files/$name.part"; echo "The Ubuntu image did not match its checksum; run this again" >&2; exit 1; }
    mv "$work/files/$name.part" "$work/files/$name"
  fi
  echo "$work/files/$name"
}

guest_tools() {
  local iso="$work/files/utm-guest-tools.iso"
  if [ ! -f "$iso" ]; then
    curl -fL -C - --retry 20 --retry-all-errors --retry-delay 5 --speed-limit 1000 --speed-time 30 \
      -o "$iso.part" https://getutm.app/downloads/utm-guest-tools-latest.iso >&2
    mv "$iso.part" "$iso"
  fi
  echo "$iso"
}

files() {
  mkdir -p "$work/files"
  installer linux; installer windows; ubuntu_image; guest_tools
  du -sh "$work/files"
}

payload() { # payload DIR LABEL OUT.iso : a CD image of DIR
  rm -f "$3" "$3.iso"
  hdiutil makehybrid -quiet -iso -joliet -default-volume-name "$2" -o "$3.iso" "$1"
  mv "$3.iso" "$3"
}

taken() { osascript -e 'on run argv' -e 'tell application "UTM" to return exists virtual machine named (item 1 of argv)' -e 'end run' "$1"; }

ready_utm() {
  open -g /Applications/UTM.app; sleep 5
  # The first call makes macOS ask whether this terminal may control UTM.
  osascript -e 'with timeout of 300 seconds' -e 'tell application "UTM" to get UTM version' -e 'end timeout'
}

linux_disc() { # the setup disc: what to install, Still, and the photos
  local deb stage; deb=$(installer linux); stage=$(mktemp -d)
  cp "$here/linux/user-data" "$here/linux/meta-data" "$stage/"
  cp "$deb" "$stage/still.deb"
  "$here/pick-photos.sh" "$1" "$stage/photos.tar"
  payload "$stage" CIDATA "$work/still-linux.img"; rm -rf "$stage"
}

linux() {
  local photos=${1:?which photo folder?} name="Still on Linux" image
  mkdir -p "$work/files"; ready_utm
  [ "$(taken "$name")" = false ] || { echo "UTM already has a VM called $name"; exit 1; }
  image=$(ubuntu_image); linux_disc "$photos"
  cp "$image" "$work/ubuntu.qcow2"
  osascript - "$name" "$qemu" "$vm_ram" "$vm_cpus" "$work/ubuntu.qcow2" "$work/still-linux.img" "$hv" "$disc" <<'A'
on run argv
  set {vmName, cpu, ram, cores, disk, seed, hv, disc} to argv
  set seedFile to (POSIX file seed) as alias -- outside the tell block, or UTM looks it up itself

  with timeout of 600 seconds
    tell application "UTM"
      if disc is "USB" then
        set seedDrive to {removable:true, interface:USB, source:seedFile}
      else
        set seedDrive to {interface:VirtIO, source:seedFile, raw:true}
      end if
      set vm to make new virtual machine with properties {backend:qemu, configuration:{name:vmName, architecture:cpu, memory:(ram as integer), cpu cores:(cores as integer), uefi:true, hypervisor:(hv is "true"), drives:{{interface:VirtIO, source:(POSIX file disk)}, seedDrive}, displays:{{hardware:"virtio-gpu-pci", dynamic resolution:true}}, network interfaces:{{mode:emulated}}, sound devices:{{hardware:"intel-hda"}}}}
      set config to configuration of vm
      set allDrives to drives of config
      set item 1 of allDrives to (item 1 of allDrives) & {guest size:40960}
      set drives of config to allDrives
      update configuration of vm with config
      start vm
      return id of vm
    end tell
  end timeout
end run
A
  rm -f "$work/ubuntu.qcow2" # UTM keeps its own copy
  echo "The Linux VM is setting itself up: 5 to 20 minutes, one restart, then Still opens."
}

fix_linux() { # for a Linux VM made while its setup disc was on USB, which Ubuntu can miss at start
  local photos=${1:?which photo folder?}
  ready_utm
  /Applications/UTM.app/Contents/MacOS/utmctl stop "Still on Linux" --kill 2>/dev/null || true
  linux_disc "$photos"
  osascript - "Still on Linux" "$work/still-linux.img" <<'A'
on run argv
  set seedFile to (POSIX file (item 2 of argv)) as alias
  with timeout of 300 seconds
    tell application "UTM"
      set vm to virtual machine named (item 1 of argv)
      if status of vm is not stopped then
        stop vm by force
        repeat 30 times
          if status of vm is stopped then exit repeat
          delay 1
        end repeat
      end if
      set config to configuration of vm
      -- Keep the system disk, and put the setup disc beside it as a second fixed disk.
      set drives of config to {item 1 of (drives of config), {interface:VirtIO, source:seedFile, raw:true}}
      update configuration of vm with config
      start vm
    end tell
  end timeout
end run
A
  echo "The VM has its setup disc now. It is setting itself up: progress shows in its window."
}

windows() {
  local photos=${1:?which photo folder?} iso=${2:-} name="Still on Windows" exe stage
  mkdir -p "$work/files"
  if [ -z "$iso" ]; then iso=$(find "$HOME/Downloads" "$work" -maxdepth 2 -name "$isoglob" 2>/dev/null | head -1); fi
  [ -f "$iso" ] || { echo "Download the Windows 11 $arch ISO from Microsoft first (see RUNBOOK.md)."; exit 1; }
  ready_utm
  [ "$(taken "$name")" = false ] || { echo "UTM already has a VM called $name"; exit 1; }
  exe=$(installer windows)
  stage=$(mktemp -d)
  sed "s/@ARCH@/$winarch/g" "$here/windows/autounattend.xml" > "$stage/autounattend.xml"
  cp "$here/windows/setup-still.ps1" "$stage/"
  cp "$exe" "$stage/still-setup.exe"
  "$here/pick-photos.sh" "$photos" "$stage/photos.tar"
  payload "$stage" STILL "$work/still-windows.iso"; rm -rf "$stage"
  osascript - "$name" "$qemu" "$vm_ram" "$vm_cpus" "$iso" "$work/still-windows.iso" "$(guest_tools)" <<'A'
on run argv
  set {vmName, cpu, ram, cores, installer, payload, tools} to argv
  if cpu is "aarch64" then
    set card to "virtio-ramfb"
  else
    set card to "virtio-vga"
  end if
  with timeout of 600 seconds
    tell application "UTM"
      set vm to make new virtual machine with properties {backend:qemu, configuration:{name:vmName, architecture:cpu, memory:(ram as integer), cpu cores:(cores as integer), uefi:true, tpm:true, hypervisor:true, rtc local time:true, drives:{{removable:true, interface:USB, source:(POSIX file installer)}, {interface:NVMe, guest size:65536}, {removable:true, interface:USB, source:(POSIX file payload)}, {removable:true, interface:USB, source:(POSIX file tools)}}, displays:{{hardware:card, dynamic resolution:true}}, network interfaces:{{mode:emulated}}, sound devices:{{hardware:"intel-hda"}}}}
      start vm
      return id of vm
    end tell
  end timeout
end run
A
  echo "Windows setup is starting. In its window: press a key when it says to boot from CD, choose"
  echo "'I don't have a product key', pick an edition, and read and accept Microsoft's licence."
}

case "${1:-}" in
  check | utm | files) "$1" ;;
  fix-linux) fix_linux "${2:-}" ;;
  linux | windows) cmd=$1; shift; "$cmd" "$@" ;;
  *) sed -n '2,12p' "$0"; exit 1 ;;
esac
