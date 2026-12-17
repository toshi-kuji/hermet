#!/bin/sh
# Records what the compiler says for each case of src/cases.rs: cases/<case>.check.txt (cargo check) and
# cases/<case>.build.txt (cargo build). Run from the repository's root.
set -u
for case in page-other-type page-lang-without-locales locale-on-plain island-other-type island-lang-without-locales island-query-undeclared closure-untyped path-other-type island-other-on-plain-load island-lang-on-unlocalized unlocalized-on-lang-load page-typed-without-language island-other-in-layout island-lang-in-pagebody-layout locales-without-a-type locales-inferred-other-page page-without-a-manifest; do
    for how in check build; do
        out="examples/locales-spike/cases/$case.$how.txt"
        if cargo "$how" -p hermet-locales-spike --features "$case" > "$out.all" 2>&1; then
            echo "compiles" > "$out"
        else
            grep -v "^ *Compiling\|^ *Checking\|^warning: build failed\|^ *Finished\|^ *Blocking" "$out.all" > "$out"
        fi
        rm -f "$out.all"
        echo "$case $how: $(head -1 "$out" | cut -c1-150)"
    done
done
