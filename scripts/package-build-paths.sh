# Sourced from the repository root before building Apple packages.
package_source_dir=$(pwd -P)
package_source_path=$(pwd)
package_cargo_home=${CARGO_HOME:-$HOME/.cargo}
package_rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
rustflags_separator=$(printf '\037')

append_packaging_rustflags() {
    for flag do
        CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$rustflags_separator}$flag"
    done
}

# Keep caller-supplied flags. Cargo treats RUSTFLAGS as space-separated.
if [ "${CARGO_ENCODED_RUSTFLAGS+x}" != x ]; then
    CARGO_ENCODED_RUSTFLAGS=$(
        set -f
        append_packaging_rustflags ${RUSTFLAGS:-}
        printf '%s' "${CARGO_ENCODED_RUSTFLAGS:-}"
    )
fi

append_packaging_rustflags \
    "--remap-path-prefix=$HOME=/build/home" \
    "--remap-path-prefix=$package_cargo_home=/build/cargo" \
    "--remap-path-prefix=$package_rustup_home=/build/rustup" \
    "--remap-path-prefix=$package_source_dir=/build/herdrlet"
if [ "$package_source_path" != "$package_source_dir" ]; then
    append_packaging_rustflags "--remap-path-prefix=$package_source_path=/build/herdrlet"
fi
export CARGO_ENCODED_RUSTFLAGS

prepare_packaged_binary() {
    # Compile without stripping proc macros. Strip only the final executable
    # to remove the Apple linker debug map, including prebuilt object paths.
    xcrun strip -S "$1"
    for path in "$HOME" "$package_source_dir" "$package_source_path" \
        "$package_cargo_home" "$package_rustup_home"; do
        if LC_ALL=C grep -aqF -- "${path%/}/" "$1"; then
            printf '%s\n' 'The packaged executable contains a private build path.' >&2
            exit 1
        fi
    done
}
