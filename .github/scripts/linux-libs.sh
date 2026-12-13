#!/usr/bin/env bash
# The Linux libraries Bevy and the launcher's window (eframe) link: ALSA, udev, Wayland
# and xkbcommon. Every workflow step that needs them runs this script (#7290).
#
# Some hosted runners come up with an apt that knows no Ubuntu archive: `apt-get update`
# fetches only packages.microsoft.com, and the install fails with "Unable to locate
# package" for all four [observed 2026-12-10, main's CI run 48609761595 attempt 1, on
# Ubuntu 26.04 "resolute"]. Retrying the update on such a runner fetches the same lists,
# so when apt lists none of the packages the script says which sources it has and adds
# the Ubuntu archive for the runner's own release before updating again. On a healthy
# runner nothing is added.
set -uo pipefail

pkgs=(libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev)
added=0

for attempt in 1 2 3; do
  sudo apt-get update || echo "::warning::apt-get update failed (attempt $attempt)"
  if ! apt-cache show "${pkgs[0]}" >/dev/null 2>&1 && [ "$added" -eq 0 ]; then
    codename="$(. /etc/os-release && echo "${VERSION_CODENAME:-}")"
    echo "::warning::apt knows no Ubuntu package on this runner; its sources:"
    grep -rhs '^[^#]' /etc/apt/sources.list /etc/apt/sources.list.d/ || true
    if [ -n "$codename" ]; then
      echo "Adding the Ubuntu archive for $codename"
      printf '%s\n' \
        "deb http://archive.ubuntu.com/ubuntu $codename main universe" \
        "deb http://archive.ubuntu.com/ubuntu $codename-updates main universe" \
        "deb http://security.ubuntu.com/ubuntu $codename-security main universe" |
        sudo tee /etc/apt/sources.list.d/nvf-ubuntu-archive.list
      added=1
      sudo apt-get update || echo "::warning::apt-get update failed after adding the archive"
    fi
  fi
  if sudo apt-get install -y "${pkgs[@]}"; then
    exit 0
  fi
  echo "::warning::installing the Linux libraries failed (attempt $attempt)"
  sleep $((attempt * 15))
done

echo "::error::could not install ${pkgs[*]}"
exit 1
