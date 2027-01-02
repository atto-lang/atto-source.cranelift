#!/bin/sh
# copy-event-sourced-reader.sh LLVM: copy the reader of event-sourced actors from a checkout
# of atto-source.llvm, without its tests. They are modules of this crate, because this
# repository allows no local packages.
set -eu
[ $# = 1 ] || { echo "usage: $0 path/to/atto-source.llvm" >&2; exit 2; }
to="$(cd "$(dirname "$0")/../src/event_sourced_reader" && pwd -P)"
for name in diag primitive_spelling lexer event_sourced; do
  sed -e '/^#\[cfg(test)\]$/,$d' -e 's/^use crate::/use super::/' "$1/frontend/src/$name.rs" > "$to/$name.rs"
  if grep -n 'crate::' "$to/$name.rs"; then echo "$name.rs uses more of its crate now" >&2; exit 1; fi
done
git -C "$1" rev-parse HEAD > "$to/SOURCE"
