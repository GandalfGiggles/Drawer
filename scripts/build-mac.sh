#!/bin/sh
# Builds Drawer for the Mac and puts Drawer.app in Drawer/app, beside the code folder. The app is
# portable: there is no installer, and it can be moved anywhere.
#   build-mac.sh              build the optimised app
#   build-mac.sh --check      first check style and licences, look for mistakes and run the tests
#   build-mac.sh --run        open it afterwards
#   build-mac.sh --into DIR   put Drawer.app into another folder
# The program is built in Drawer/build, or in CARGO_TARGET_DIR if that is set.
# It ends with 2 if there is too little memory, 4 if Drawer is open, 1 if something else fails.
#
# It builds for the Mac that runs it, which is Apple silicon here. One app for Intel Macs too would
# need `rustup target add x86_64-apple-darwin`, a build for each with `--target`, and `lipo -create`
# to join the two programs in Contents/MacOS/Drawer.
set -eu

# The oldest macOS it runs on: what Rust itself needs on Apple silicon.
minimum=11.0
identifier=io.github.gandalfgiggles.drawer

say() { printf '%s\n' "$1"; }
fail() {
    printf '%s\n' "$1" >&2
    exit "${2:-1}"
}
usage() { say "Usage: build-mac.sh [--check] [--run] [--into FOLDER]"; }

check='' run='' into=''
while [ $# -gt 0 ]; do
    case $1 in
        --check) check=yes ;;
        --run) run=yes ;;
        --into)
            [ $# -ge 2 ] || fail "--into needs a folder."
            into=$2
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) fail "build-mac.sh does not know $1. $(usage)" ;;
    esac
    shift
done

[ "$(uname -s)" = Darwin ] || fail "This script is for the Mac. On Windows use scripts\\build.ps1."
code=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
root=$(dirname -- "$code")
into=${into:-$root/app}
target=${CARGO_TARGET_DIR:-$root/build}
# Folders that are given are meant from where the script was started.
case $into in /*) ;; *) into=$PWD/$into ;; esac
case $target in /*) ;; *) target=$PWD/$target ;; esac

xcode-select -p >/dev/null 2>&1 ||
    fail "Apple's Command Line Tools are missing. Run: xcode-select --install"
# Xcode refuses everything until its licence is accepted. The small tools are enough for Drawer.
tools=/Library/Developer/CommandLineTools
if ! xcrun --find cc >/dev/null 2>&1 && [ -x "$tools/usr/bin/cc" ]; then
    export DEVELOPER_DIR="$tools"
fi
cargo=${CARGO:-$(command -v cargo || true)}
if [ -z "$cargo" ] && [ -x "$HOME/.cargo/bin/cargo" ]; then
    cargo=$HOME/.cargo/bin/cargo
    PATH=$HOME/.cargo/bin:$PATH
fi
if [ -z "$cargo" ]; then
    fail "Rust is missing. Install it from https://rustup.rs, with the minimal profile."
fi

# Other work runs on this Mac too, so a heavy step begins only when 2 GB of memory are free, as
# the system itself counts it. It waits for up to 5 minutes.
wait_memory() {
    total=$(sysctl -n hw.memsize)
    waited=0
    while true; do
        percent=$(sysctl -n kern.memorystatus_level 2>/dev/null || true)
        [ -n "$percent" ] || return 0
        free=$((total / 100 * percent / 1048576))
        [ "$free" -lt 2048 ] || break
        [ "$waited" -lt 300 ] ||
            fail "Not built: only $free MB of memory are free, 2048 MB are needed." 2
        sleep 5
        waited=$((waited + 5))
    done
    say "Free memory: $((free / 1024)).$((free % 1024 * 10 / 1024)) GB"
}

step() { "$@" || fail "Failed: $*"; }

# Lower than normal, so the Mac stays usable.
renice -n 10 -p $$ >/dev/null 2>&1 || true
export CARGO_TARGET_DIR="$target"
export MACOSX_DEPLOYMENT_TARGET="$minimum"
cd "$code"
if [ -n "$check" ]; then
    step "$cargo" fmt --all --check
    step env CARGO="$cargo" python3 scripts/licences-mac.py --check
    wait_memory
    step "$cargo" clippy --release --workspace --all-targets --locked -- -D warnings
    wait_memory
    step "$cargo" test --release --workspace --locked
fi
wait_memory
step "$cargo" build --release --locked -p app
program=$target/release/Drawer
[ -x "$program" ] || fail "The build made no program at $program."

# The version is the one of Cargo.toml. The Mac wants only numbers and dots.
version=$(awk -F'"' '/^\[/ { on = ($0 == "[workspace.package]") }
    on && /^version[ \t]*=/ { print $2; exit }' Cargo.toml)
[ -n "$version" ] || fail "There is no version in Cargo.toml."
numbers=${version%%[-+]*}

# Everything is made beside the goal and moved there at the end, so there is never half an app.
mkdir -p "$into"
goal=$into/Drawer.app
making=$(mktemp -d "$into/.building.XXXXXX")
tidy() {
    # Stopped between the two moves at the end, the old app goes back first.
    [ ! -e "$making/old.app" ] || [ -e "$goal" ] || mv "$making/old.app" "$goal"
    rm -rf "$making"
}
trap tidy EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
app=$making/Drawer.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -X "$program" "$app/Contents/MacOS/Drawer"
cp -X crates/app/icon.icns "$app/Contents/Resources/icon.icns"

# macOS asks once for each of these places, and shows this sentence with its question.
places=
for place in DesktopFolder DocumentsFolder DownloadsFolder RemovableVolumes NetworkVolumes \
    FileProviderDomain; do
    places="$places
    <key>NS${place}UsageDescription</key>
    <string>Drawer opens and saves your drawings there.</string>"
done

# .drawer files belong to Drawer. Pictures can be opened with it, but it never takes them over.
# The empty UTTypeIcons lets the system draw the icon of .drawer files from the icon of the app.
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Drawer</string>
    <key>CFBundleExecutable</key>
    <string>Drawer</string>
    <key>CFBundleIconFile</key>
    <string>icon</string>
    <key>CFBundleIdentifier</key>
    <string>$identifier</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Drawer</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$numbers</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>MacOSX</string>
    </array>
    <key>CFBundleVersion</key>
    <string>$numbers</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.graphics-design</string>
    <key>LSMinimumSystemVersion</key>
    <string>$minimum</string>
    <key>NSHighResolutionCapable</key>
    <true/>$places
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Drawer drawing</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSHandlerRank</key>
            <string>Owner</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>$identifier.drawing</string>
            </array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Picture</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.png</string>
                <string>public.jpeg</string>
                <string>org.webmproject.webp</string>
                <string>com.microsoft.bmp</string>
                <string>public.heic</string>
                <string>public.heif</string>
                <string>public.avif</string>
                <string>public.tiff</string>
                <string>com.compuserve.gif</string>
                <string>public.jpeg-xl</string>
                <string>public.jpeg-2000</string>
                <string>public.camera-raw-image</string>
            </array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>$identifier.drawing</string>
            <key>UTTypeDescription</key>
            <string>Drawer drawing</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.data</string>
            </array>
            <key>UTTypeIcons</key>
            <dict/>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>drawer</string>
                </array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
EOF
step plutil -lint -s "$app/Contents/Info.plist"

# Signed without an Apple certificate ("ad-hoc"), which is enough to run it on the Mac that built
# it. Leftover marks on the files would make the signature invalid.
xattr -cr "$app"
signed=$(codesign --force --sign - "$app" 2>&1) || fail "Signing failed: $signed"
step codesign --verify --strict "$app"

if [ -e "$goal" ]; then
    there=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$goal/Contents/Info.plist" \
        2>/dev/null || true)
    [ "$there" = "$identifier" ] ||
        fail "Something else is at $goal. Move it away and run this again."
    # Somebody could be drawing in it, so it is never closed or replaced under their hands.
    if [ -e "$goal/Contents/MacOS/Drawer" ] &&
        /usr/sbin/lsof -a -d txt -t -- "$goal/Contents/MacOS/Drawer" >/dev/null 2>&1; then
        fail "Built, but not put into $goal, because Drawer is open. Close it and run this again." 4
    fi
    mv "$goal" "$making/old.app"
fi
mv "$app" "$goal" || fail "The new app could not be put into $goal."
# So that the Finder looks at it again.
touch "$goal"
size=$(du -sk "$goal" | awk '{ printf "%.1f", $1 / 1024 }')
say "Built $goal ($size MB)"
[ -z "$run" ] || open -n "$goal"
