#!/usr/bin/env bash
# Installs Ubuntu packages on a runner, updating the package lists first:
#
#   .github/scripts/apt.sh valgrind musl-tools
#
# A runner's network sometimes fails for a moment: its DNS can't resolve the archive ("Temporary
# failure resolving"), which once turned main red, or one of the archive's lists doesn't come.
# `apt-get update` takes a list that didn't come for a warning and exits 0, and the install then
# finds no package of that list: "Unable to locate package musl-tools", on a runner whose
# universe list failed. So each try updates and installs together, with a list that didn't come
# failing the update, and there are three tries, waiting longer each time. apt itself retries
# each download three times.
set -u
tries=3

# Updates the package lists and installs the packages, as root, until both work or it's failed
# `tries` times.
try_install() {
  local try wait=5
  for try in $(seq "$tries"); do
    sudo apt-get -o Acquire::Retries=3 -o APT::Update::Error-Mode=any update -qq &&
      sudo apt-get -o Acquire::Retries=3 install -y -qq "$@" &&
      return 0
    [ "$try" -lt "$tries" ] || break
    echo "apt-get update or install failed; trying both again in ${wait}s" >&2
    sleep "$wait"
    wait=$((wait * 3))
  done
  echo "::error::apt-get couldn't install $* in $tries tries" >&2
  return 1
}

try_install "$@"
