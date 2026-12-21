#!/usr/bin/env bash
# Counts and mutation checks for the #43 tag-model sketches.
set -uo pipefail
cd "$1"
A=haskell/wmonad/core/WMonad/Core/Sketch/PerTagOrder.hs
B=haskell/wmonad/core/WMonad/Core/Sketch/OneTag.hs
run() { nix develop -c bash -c "cd haskell/wmonad && TASTY_PATTERN=TagSketch cabal test all --offline --test-show-details=direct --test-options='--hedgehog-tests $1'" >"$2" 2>&1; echo "$?"; }
code_lines() { awk '/^import|^ *\)$|^    [A-Za-z]+,$|^module|^\) where/{next} /^\{-/{c=1} c{ if(/-\}/)c=0; next} /^ *--/{next} /^ *$/{next} {n++} END{print n}' "$1"; }
echo "code lines: A=$(code_lines $A) B=$(code_lines $B)"
echo "invariants: A=$(grep -c '^        <> \[' $A) B=$(grep -c '^        <> \[' $B) (plus 3 shared output invariants each)"
echo "full run, 2000 cases per property: exit $(run 2000 "$2/full.log")"
grep -E 'tests passed|failed' "$2/full.log"
mutant() { # name file old new
  cp "$2" "$2.orig"
  python3 - "$2" "$3" "$4" <<'PY'
import sys
p,old,new=sys.argv[1:4]
s=open(p).read()
assert s.count(old)==1,(old,s.count(old))
open(p,'w').write(s.replace(old,new))
PY
  code=$(run 200 "$SCR/mut-$1.log")
  echo "mutant $1: exit $code; failing: $(grep -E 'FAIL' "$SCR/mut-$1.log" | sed 's/: *FAIL.*//;s/^ *//' | sort -u | paste -sd';')"
  command cp -f "$2.orig" "$2"; command rm -f "$2.orig"
}
SCR=$2
mutant A-return-at-master $A '(insertAt i w)' '(insertAt 0 w)'
mutant A-render-no-dedupe $A '(o, nub (concatMap' '(o, id (concatMap'
mutant A-close-leaves-orders $A 'Just win -> (leave w (windowTags win) m){windows' 'Just win -> (leave w (NonEmpty.head (windowTags win) :| []) m){windows'
mutant A-pull-keeps-home $A '(enter w t (leave w tags m))' '(enter w t m)'
mutant B-return-at-master $B '(insertAt i w)' '(insertAt 0 w)'
mutant B-pull-keeps-home $B '(Just b)) (leave w tag m)' '(Just b)) m'
git status --short
