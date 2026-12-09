#!/bin/bash
# AppPad: runs a project's app modules the way their IDEs do (Android Studio, Xcode, Fleet).
#
#   apppad.sh android run [debug|release]   build, install, launch, follow logcat
#   apppad.sh android bundle [release]      build the Android App Bundle, print where it is
#   apppad.sh android apk [release]         build the APKs, print where they are
#   apppad.sh ios run                       build with xcodebuild, install, launch, follow output
#   apppad.sh desktop run|package           run / package a Compose desktop app (or npm Tauri/Electron)
#   apppad.sh web run|build [wasmJs|js|npm] serve a web app and open it in the chosen browser
#   apppad.sh sync STEP...                  gradle, node:<pm>[:<dir>], pods:<dir>, swift, cargo
#
# Runs in the project root. AppPad writes this file; edits are replaced on the next run.
# AppPad passes the choice it shows in its header:
#   APPPAD_DEVICE   device id: an adb serial, avd:<name>, sim:<udid>, ios:<udid>, host,
#                   browser:<app name>
#   APPPAD_MODULE   module: a Gradle path (:androidApp), an Xcode project or workspace path, or a
#                   folder with package.json
# Overrides: ANDROID_SERIAL (device), APPPAD_ANDROID_FLAVOR ("free"), APPPAD_LOGCAT=0 (do not
# follow logcat after launch), APPPAD_IOS_SCHEME, APPPAD_IOS_CONFIGURATION (Debug),
# APPPAD_GRADLE_ARGS (extra Gradle options, e.g. "-Pdesktop.enabled=true --offline").

bold() { printf '\033[1m%s\033[0m\n' "$*"; }
dim() { printf '\033[2m%s\033[0m\n' "$*"; }
ok() { printf '\033[32m✓ %s\033[0m\n' "$*"; }
warn() { printf '\033[33m! %s\033[0m\n' "$*"; }
fail() {
    printf '\033[31m✗ %s\033[0m\n' "$*" >&2
    exit 1
}
# Asks a yes/no question on the terminal; no answer (no terminal) is "no".
confirm() {
    [ -t 0 ] || return 1
    printf '\033[33m? %s [y/N] \033[0m' "$1"
    read -r answer || return 1
    case $answer in [yY]*) return 0 ;; *) return 1 ;; esac
}
cap() { printf '%s%s' "$(printf %s "${1:0:1}" | tr '[:lower:]' '[:upper:]')" "${1:1}"; }
uncap() { printf '%s%s' "$(printf %s "${1:0:1}" | tr '[:upper:]' '[:lower:]')" "${1:1}"; }
# The n-th of the remaining arguments: nth 2 a b c prints b.
nth() {
    local n=$1 i=0 item
    shift
    for item in "$@"; do
        i=$((i + 1))
        [ "$i" -eq "$n" ] && { printf %s "$item"; return; }
    done
    printf %s "$1"
}
# Prints the choices numbered and reads one; prints the chosen item (the first by default).
ask() {
    local prompt=$1 mark=$2 i=1 item answer
    shift 2
    for item in "$@"; do
        if [ -n "$mark" ] && [ "$item" = "$mark" ]; then
            printf '  %d) %s  ← current\n' "$i" "$(label "$item")" >&2
        else
            printf '  %d) %s\n' "$i" "$(label "$item")" >&2
        fi
        i=$((i + 1))
    done
    printf '%s [1]: ' "$prompt" >&2
    read -r answer
    case $answer in '' | *[!0-9]*) answer=1 ;; esac
    nth "$answer" "$@"
}
label() { printf %s "$1"; }
# file:// address of a path, for terminals that open links (OSC 8).
file_url() { printf 'file://%s' "$(printf %s "$1" | sed 's/%/%25/g; s/ /%20/g; s/#/%23/g; s/?/%3F/g')"; }
link() { printf '\033]8;;%s\033\\%s\033]8;;\033\\' "$1" "$2"; }

root=$PWD
platform=$1
SECONDS=0
device=$APPPAD_DEVICE

# Gradle with the extra options of APPPAD_GRADLE_ARGS (like the IDE's Gradle command-line options).
gradlew() {
    [ -f "$root/gradlew" ] || fail "No gradlew in $root: open the project's root folder."
    # shellcheck disable=SC2086 # the options are split like a command line
    if [ -x "$root/gradlew" ]; then "$root/gradlew" $APPPAD_GRADLE_ARGS "$@"; else sh "$root/gradlew" $APPPAD_GRADLE_ARGS "$@"; fi
}

# Java: like Android Studio, use its bundled JDK when JAVA_HOME is not set. Xcode builds keep the
# user's own setting (see do_ios_run), as Xcode does.
user_java_home=${JAVA_HOME-}
if [ -z "$JAVA_HOME" ]; then
    for jbr in "/Applications/Android Studio.app/Contents/jbr/Contents/Home" \
        "$HOME/Applications/Android Studio.app/Contents/jbr/Contents/Home" \
        "/Applications/Android Studio Preview.app/Contents/jbr/Contents/Home" \
        "/opt/android-studio/jbr" "$HOME/android-studio/jbr"; do
        if [ -x "$jbr/bin/java" ]; then
            export JAVA_HOME="$jbr"
            break
        fi
    done
fi

# Android SDK and adb: local.properties first, as Gradle reads it.
sdk=""
if [ -f "$root/local.properties" ]; then
    sdk=$(sed -n 's/^[[:space:]]*sdk\.dir[[:space:]]*=[[:space:]]*//p' "$root/local.properties" | tail -n 1 | sed 's/\\:/:/g; s/\\\\/\\/g')
fi
[ -n "$sdk" ] || sdk=${ANDROID_HOME:-$ANDROID_SDK_ROOT}
if [ -z "$sdk" ]; then
    for d in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
        if [ -d "$d" ]; then
            sdk=$d
            break
        fi
    done
fi
[ -n "$sdk" ] && [ -z "$ANDROID_HOME" ] && export ANDROID_HOME="$sdk"
adb=adb
[ -n "$sdk" ] && [ -x "$sdk/platform-tools/adb" ] && adb="$sdk/platform-tools/adb"

# Gradle paths of the projects that settings.gradle(.kts) includes, one per line.
included() {
    local settings
    for settings in "$root/settings.gradle.kts" "$root/settings.gradle"; do
        [ -f "$settings" ] || continue
        perl -0777 -ne '
            s{/\*.*?\*/}{}gs; s{//[^\n]*}{}g;
            while (/\binclude\s*[(\s]\s*((?:["\x27][^"\x27]+["\x27][\s,]*)+)/g) {
                my $list = $1;
                while ($list =~ /["\x27]([^"\x27]+)["\x27]/g) { print "$1\n" }
            }' "$settings"
        return
    done
}
module_dir() { printf '%s/%s' "$root" "$(printf %s "${1#:}" | tr ':' '/')"; }
build_file() {
    local f
    for f in "$1/build.gradle.kts" "$1/build.gradle"; do
        [ -f "$f" ] && { printf %s "$f"; return; }
    done
}
# Whether a build file applies an Android application plugin (directly or through a convention
# plugin alias such as libs.plugins.android.application or core.android.app).
is_app() {
    grep -v 'apply false' "$1" | grep -Eq 'com\.android\.application|android[.-]application|androidApplication|android\.app([^a-zA-Z]|$)|applicationId'
}

find_module() {
    if [ -n "$APPPAD_MODULE" ]; then
        module=":${APPPAD_MODULE#:}"
        return
    fi
    local apps="" m file
    for m in $(included); do
        m=":${m#:}"
        file=$(build_file "$(module_dir "$m")")
        [ -n "$file" ] && is_app "$file" && apps="$apps $m"
    done
    set -- $apps
    case $# in
        0) fail "No Android application module in settings.gradle: set APPPAD_MODULE (e.g. :app)." ;;
        1) module=$1 ;;
        *)
            module=$1
            for m in "$@"; do
                case $m in :app | :androidApp) module=$m ;; esac
            done
            dim "Application modules: $* (using $module; set APPPAD_MODULE to change)"
            ;;
    esac
}

# Product flavor of the module, empty when it has none.
find_flavor() {
    flavor=$APPPAD_ANDROID_FLAVOR
    [ -n "$flavor" ] && return
    grep -q 'productFlavors' "$build" || return
    dim "Looking up product flavors…"
    local flavors
    flavors=$(gradlew -q "$module:tasks" --all 2>/dev/null | sed -n 's/^assemble\([A-Z][A-Za-z0-9]*\)Debug .*/\1/p' | sort -u)
    set -- $flavors
    [ $# -eq 0 ] && return
    if [ $# -gt 1 ] && [ -t 0 ]; then
        flavor=$(uncap "$(ask Flavor "" "$@")")
    else
        flavor=$(uncap "$1")
    fi
    dim "Flavor: $flavor (set APPPAD_ANDROID_FLAVOR to choose another)"
}

# Devices adb sees: "serial state model" per line.
device_list() {
    "$adb" devices -l 2>/dev/null | sed 1d | awk 'NF {
        model = ""
        for (i = 3; i <= NF; i++) if ($i ~ /^model:/) model = substr($i, 7)
        gsub(/_/, " ", model)
        print $1, $2, model
    }'
}
device_name() {
    local name
    name=$(device_list | awk -v s="$1" '$1 == s { $1 = ""; $2 = ""; sub(/^ +/, ""); print }')
    case $1 in emulator-*) [ -n "$name" ] || name=emulator ;; esac
    printf '%s (%s)' "${name:-device}" "$1"
}
is_ready() { device_list | awk -v s="$1" '$1 == s && $2 == "device" { found = 1 } END { exit !found }'; }

# Picks the device to deploy to: ANDROID_SERIAL, the device chosen in AppPad's header (an AVD that
# is not running is started first), else a plugged-in phone before an emulator.
pick_device() {
    "$adb" start-server >/dev/null 2>&1 || fail "adb did not start ($adb)."
    serial=${ANDROID_SERIAL:-$device}
    case $serial in
        avd:*) boot_avd "${serial#avd:}"; return ;;
        ?*)
            is_ready "$serial" && return
            device_list | awk -v s="$serial" '$1 == s { print $2 }' | while read -r state; do
                case $state in
                    unauthorized) fail "$serial is unauthorized: unlock the phone and allow USB debugging." ;;
                    offline) fail "$serial is offline: reconnect the cable or restart adb." ;;
                esac
            done
            fail "$serial is not connected: plug it in, or choose another device in AppPad's device menu."
            ;;
    esac
    serial=$(device_list | awk '$2 == "device" && $1 !~ /^emulator-/ { print $1; exit }')
    [ -n "$serial" ] && return
    serial=$(device_list | awk '$2 == "device" { print $1; exit }')
    [ -n "$serial" ] && return
    fail "No device connected. Plug in a phone with USB debugging on, or choose an emulator in AppPad's device menu."
}

# Starts the emulator of an AVD (it keeps running after this task, like Android Studio's) and waits
# until Android has booted; serial is its adb serial.
boot_avd() {
    local avd=$1 s name emulator log
    for s in $(device_list | awk '$1 ~ /^emulator-/ && $2 == "device" { print $1 }'); do
        name=$("$adb" -s "$s" emu avd name 2>/dev/null | head -n 1 | tr -d '\r')
        if [ "$name" = "$avd" ]; then
            serial=$s
            return
        fi
    done
    emulator="$sdk/emulator/emulator"
    [ -x "$emulator" ] || fail "No emulator in the Android SDK ($sdk): install it with the SDK Manager."
    log="${TMPDIR:-/tmp}/apppad-emulator-$avd.log"
    bold "▶ Starting emulator $avd"
    # Its own session: stopping this task does not take the emulator down.
    perl -e 'setpgrp(0, 0); exec @ARGV' "$emulator" -avd "$avd" >"$log" 2>&1 </dev/null &
    local i=0
    while [ $i -lt 180 ]; do
        for s in $(device_list | awk '$1 ~ /^emulator-/ { print $1 }'); do
            name=$("$adb" -s "$s" emu avd name 2>/dev/null | head -n 1 | tr -d '\r')
            if [ "$name" = "$avd" ]; then
                serial=$s
                "$adb" -s "$serial" wait-for-device >/dev/null 2>&1
                while [ "$("$adb" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" != 1 ]; do
                    sleep 1
                done
                ok "Emulator $avd is up ($serial)"
                return
            fi
        done
        sleep 1
        i=$((i + 1))
    done
    fail "The emulator $avd did not start in 3 minutes (log: $log)."
}

# Installs the APK, offering to uninstall first when the signatures differ (like Android Studio).
install_apk() {
    local out
    out=$("$adb" -s "$serial" install -r -t "$1" 2>&1)
    printf '%s\n' "$out" | grep -v '^Performing'
    printf '%s' "$out" | grep -q '^Success' && return 0
    case $out in
        *INSTALL_FAILED_UPDATE_INCOMPATIBLE* | *"signatures do not match"*)
            confirm "The installed $appid has a different signature. Uninstall it (its data is deleted) and install again?" ||
                fail "Install cancelled."
            ;;
        *INSTALL_FAILED_VERSION_DOWNGRADE*)
            confirm "The installed $appid is newer. Uninstall it (its data is deleted) and install again?" ||
                fail "Install cancelled."
            ;;
        *INSTALL_PARSE_FAILED_NO_CERTIFICATES* | *INSTALL_FAILED_INVALID_APK*)
            fail "The APK is not signed: add a signingConfig to the $build_type build type." ;;
        *) fail "Install failed." ;;
    esac
    "$adb" -s "$serial" uninstall "$appid" >/dev/null 2>&1
    out=$("$adb" -s "$serial" install -r -t "$1" 2>&1)
    printf '%s\n' "$out" | grep -v '^Performing'
    printf '%s' "$out" | grep -q '^Success' || fail "Install failed."
}

shell() { "$adb" -s "$serial" shell "$@" 2>/dev/null | tr -d '\r'; }

# Follows the app's log like Android Studio's Logcat, picking up a restarted process. Stop (the
# terminal hangs up) also stops the app, as Android Studio's Stop does.
follow_logcat() {
    local pid last=""
    logcat=""
    stop_app() {
        [ -n "$logcat" ] && kill "$logcat" 2>/dev/null
        "$adb" -s "$serial" shell am force-stop "$appid" >/dev/null 2>&1
        printf '\n'
        dim "Stopped $appid."
        exit 0
    }
    trap stop_app HUP INT TERM
    trap '[ -n "$logcat" ] && kill "$logcat" 2>/dev/null' EXIT
    while :; do
        pid=$(shell pidof -s "$appid")
        if [ -n "$pid" ] && [ "$pid" != "$last" ]; then
            [ -n "$logcat" ] && kill "$logcat" 2>/dev/null
            dim "── logcat $appid (pid $pid) ──"
            if [ -n "$since" ]; then
                "$adb" -s "$serial" logcat -v color -v threadtime -T "$since" --pid="$pid" &
            else
                "$adb" -s "$serial" logcat -v color -v threadtime --pid="$pid" &
            fi
            logcat=$!
            last=$pid
        elif [ -z "$pid" ] && [ -n "$last" ]; then
            sleep 1
            [ -n "$logcat" ] && kill "$logcat" 2>/dev/null
            logcat=""
            dim "── process $last ended ──"
            since=$(shell date +'%m-%d %H:%M:%S.000')
            last=""
        fi
        sleep 1
    done
}

# The output-metadata.json that lists the APKs of variant $1 (like "freeDebug") of the module in
# $dir, as Android Studio finds it: through the listing redirect that the Android Gradle plugin
# writes for the IDE (the APKs are under build/intermediates/apk with recent plugins, and only
# under build/outputs/apk with older ones), else the newest listing of that variant.
apk_listing() {
    local name redirect rel listing f
    name=$(uncap "$1")
    redirect=$(find "$dir/build/intermediates/apk_ide_redirect_file/$name" -name redirect.txt 2>/dev/null | head -n 1)
    if [ -n "$redirect" ]; then
        rel=$(sed -n 's/^listingFile=//p' "$redirect" | head -n 1)
        case $rel in
            /*) listing=$rel ;;
            ?*) listing="$(cd "$(dirname "$redirect")" && cd "$(dirname "$rel")" 2>/dev/null && pwd)/$(basename "$rel")" ;;
        esac
        [ -f "$listing" ] && { printf '%s\n' "$listing"; return; }
    fi
    find "$dir/build/intermediates/apk" "$dir/build/outputs/apk" -name output-metadata.json 2>/dev/null |
        while read -r f; do
            grep -q "\"variantName\"[[:space:]]*:[[:space:]]*\"$name\"" "$f" &&
                printf '%s %s\n' "$(stat -f %m "$f" 2>/dev/null || stat -c %Y "$f")" "$f"
        done | sort -rn | head -n 1 | cut -d' ' -f2-
}

# The APK files (full paths) listed in output-metadata.json $1, one per line.
listed_apks() {
    sed -n 's/.*"outputFile"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" |
        while read -r f; do printf '%s/%s\n' "$(dirname "$1")" "$f"; done
}

do_android_run() {
    build_type=${1:-debug}
    find_module
    dir=$(module_dir "$module")
    build=$(build_file "$dir")
    find_flavor
    pick_device
    local name variant abis
    name=$(device_name "$serial")
    variant="$(cap "$flavor")$(cap "$build_type")"
    abis=$(shell getprop ro.product.cpu.abilist)
    [ -n "$abis" ] || abis=$(shell getprop ro.product.cpu.abi)
    bold "▶ $module:assemble$variant → $name"
    gradlew "$module:assemble$variant" ${abis:+"-Pandroid.injected.build.abi=$abis"} || fail "Build failed."

    local meta apk files primary
    meta=$(apk_listing "$variant")
    [ -n "$meta" ] || fail "Built, but Gradle listed no APK for $variant (looked in $dir/build/intermediates/apk and $dir/build/outputs/apk)."
    appid=$(sed -n 's/.*"applicationId"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$meta" | head -n 1)
    files=$(listed_apks "$meta")
    primary=${abis%%,*}
    apk=$(printf '%s\n' "$files" | grep -F -- "$primary" | head -n 1)
    [ -n "$apk" ] || apk=$(printf '%s\n' "$files" | grep -i universal | head -n 1)
    [ -n "$apk" ] || apk=$(printf '%s\n' "$files" | head -n 1)
    [ -f "$apk" ] || fail "APK missing: $apk"

    bold "▶ Installing $(basename "$apk") on $name"
    install_apk "$apk"
    since=$(shell date +'%m-%d %H:%M:%S.000')
    "$adb" -s "$serial" shell am force-stop "$appid" >/dev/null 2>&1
    local component out
    component=$(shell cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER "$appid" | tail -n 1)
    case $component in
        */*) out=$(shell am start -n "$component" -a android.intent.action.MAIN -c android.intent.category.LAUNCHER) ;;
        *) out=$(shell monkey -p "$appid" -c android.intent.category.LAUNCHER 1) ;;
    esac
    case $out in *Error* | *"No activities found"*) printf '%s\n' "$out"; fail "Could not launch $appid." ;; esac
    ok "Launched $appid on $name in ${SECONDS}s"
    [ "$APPPAD_LOGCAT" = 0 ] && exit 0
    follow_logcat
}

# Prints a file as a link that the terminal opens, with its size.
show_file() {
    printf '  %s  \033[2m%s\033[0m\n' "$(link "$(file_url "$1")" "$1")" "$(du -h "$1" | cut -f1 | tr -d ' ')"
}
show_folder() { printf '  %s\n' "$(link "$(file_url "$1/")" "Open folder: $1")"; }

# Builds the release bundle (kind bundle) or APKs (kind apk) and prints where they are.
do_android_build() {
    kind=$1
    build_type=${2:-release}
    find_module
    dir=$(module_dir "$module")
    build=$(build_file "$dir")
    find_flavor
    local variant name files f mapping out
    variant="$(cap "$flavor")$(cap "$build_type")"
    name=$(uncap "$variant")
    if [ "$kind" = bundle ]; then
        bold "▶ $module:bundle$variant"
        gradlew "$module:bundle$variant" || fail "Bundle failed."
        out="$dir/build/outputs/bundle/$name"
        files=$(ls -t "$out/"*.aab 2>/dev/null | head -n 1)
    else
        bold "▶ $module:assemble$variant"
        gradlew "$module:assemble$variant" || fail "Build failed."
        local meta
        meta=$(apk_listing "$variant")
        out="$dir/build/outputs/apk"
        if [ -n "$meta" ]; then
            out=$(dirname "$meta")
            files=$(listed_apks "$meta" | while read -r f; do [ -f "$f" ] && printf '%s\n' "$f"; done)
        fi
    fi
    [ -n "$files" ] || fail "Built, but nothing found in $out."
    ok "Built in ${SECONDS}s"
    printf '%s\n' "$files" | while read -r f; do show_file "$f"; done
    show_folder "$out"
    mapping="$dir/build/outputs/mapping/$name/mapping.txt"
    [ -f "$mapping" ] && printf '  %s\n' "$(link "$(file_url "$mapping")" "R8 mapping: $mapping")"
    true
}

do_gradle_sync() {
    local init tasks
    init=$(mktemp "${TMPDIR:-/tmp}/apppad-sync.XXXXXX")
    trap 'rm -f "$init"' EXIT
    cat >"$init" <<'GRADLE'
// Resolves what Android Studio resolves on sync: the compile and runtime classpaths of the
// debug variant (and the plain JVM and Kotlin ones) in every project, so a missing dependency
// shows now instead of at the next build.
allprojects { p ->
    p.tasks.register('apppadResolveDependencies') {
        group = 'apppad'
        def configs = p.configurations.matching { c ->
            c.canBeResolved &&
                c.name ==~ /(?i).*(compile|runtime)Classpath/ &&
                !(c.name ==~ /(?i).*(test|release|benchmark|nonminified|baseline|lint|kapt|ksp|annotation|compiler|plugin).*/)
        }
        doLast {
            // Only the dependency graph, as the sync of Android Studio reports it: artifacts of
            // Android libraries are chosen per task (artifactType) and are fetched by the build.
            def failed = new LinkedHashSet()
            configs.each { c ->
                try {
                    c.incoming.resolutionResult.allDependencies.each { d ->
                        if (d instanceof org.gradle.api.artifacts.result.UnresolvedDependencyResult) {
                            failed << "${d.attempted.displayName} (${p.path}): ${d.failure.message}"
                        }
                    }
                } catch (Throwable e) {
                    def cause = e
                    while (cause.cause != null && cause.cause != cause) cause = cause.cause
                    failed << "${p.path} ${c.name}: ${cause.message}"
                }
            }
            if (!failed.isEmpty()) {
                throw new GradleException("Failed to resolve:\n  " + failed.join("\n  "))
            }
            if (!configs.isEmpty()) logger.lifecycle("${p.path}: ${configs.size()} classpaths resolved")
        }
    }
}
GRADLE
    tasks="apppadResolveDependencies"
    ls "$root"/*.gradle.kts >/dev/null 2>&1 && tasks="prepareKotlinBuildScriptModel $tasks"
    # Generated sources of the app modules (R, BuildConfig, resources) as the IDE's sync makes them.
    local m file
    for m in $(included); do
        m=":${m#:}"
        file=$(build_file "$(module_dir "$m")")
        [ -n "$file" ] && is_app "$file" && tasks="$tasks $m:generate$(cap "$APPPAD_ANDROID_FLAVOR")DebugSources"
    done
    bold "▶ Gradle sync"
    gradlew --init-script "$init" --no-configuration-cache $tasks || fail "Gradle sync failed."
    ok "Gradle synced"
}

# ── Shared by the platforms ───────────────────────────────────────────────────────────────────

# Opens a URL in the browser chosen in AppPad's header (browser:<app>), else the default one.
open_url() {
    case $device in
        browser:default) if [ "$(uname)" = Darwin ]; then open "$1"; else xdg-open "$1" >/dev/null 2>&1 & fi ;;
        browser:*)
            if [ "$(uname)" = Darwin ]; then
                open -a "${device#browser:}" "$1" 2>/dev/null || open "$1"
            else
                "${device#browser:}" "$1" >/dev/null 2>&1 &
            fi
            ;;
        *) if [ "$(uname)" = Darwin ]; then open "$1"; else xdg-open "$1" >/dev/null 2>&1 & fi ;;
    esac
}

# Copies a dev server's output through and opens the first local address it prints in the browser.
open_when_served() {
    local line plain url opened=""
    while IFS= read -r line; do
        printf '%s\n' "$line"
        [ -n "$opened" ] && continue
        plain=$(printf '%s' "$line" | sed $'s/\033\\[[0-9;]*[A-Za-z]//g')
        url=$(printf '%s' "$plain" | grep -Eo 'https?://(localhost|127\.0\.0\.1|\[::1\]|0\.0\.0\.0)(:[0-9]+)?(/[^ ,;)"]*)?' | head -n 1)
        if [ -n "$url" ]; then
            url=$(printf '%s' "$url" | sed 's#//0\.0\.0\.0#//localhost#')
            opened=1
            ok "Serving $url → ${device#browser:}"
            open_url "$url"
        fi
    done
}

# Runs a package.json script (and its arguments) of the folder APPPAD_MODULE with package manager $1.
node_script() {
    local pm=$1 script=$2 dir="$root/${APPPAD_MODULE:-.}"
    shift 2
    command -v "$pm" >/dev/null || fail "$pm is not on PATH."
    cd "$dir" || fail "No folder $dir."
    [ -d node_modules ] || { bold "▶ $pm install"; "$pm" install || fail "$pm install failed."; }
    bold "▶ $pm run $script"
    FORCE_COLOR=1 "$pm" run "$script" "$@"
}

# ── iOS ───────────────────────────────────────────────────────────────────────────────────────

# Prints the lines of xcodebuild's log that matter: what it is doing, warnings and errors.
xcode_filter() {
    if command -v xcbeautify >/dev/null; then
        xcbeautify --quieter
    else
        grep --line-buffered -E 'error:|warning: |^e: |^w: |\*\* (BUILD|ARCHIVE)|^(CompileSwift |Ld |CodeSign |PhaseScriptExecution |ProcessInfoPlistFile |> Task )' |
            sed -E 's/^(CompileSwift|Ld|CodeSign|PhaseScriptExecution|ProcessInfoPlistFile) [^ ]+ ([^ ]+).*/\1 \2/'
    fi
}

do_ios_run() {
    [ "$(uname)" = Darwin ] || fail "iOS apps build on macOS with Xcode."
    command -v xcodebuild >/dev/null || fail "Xcode is not installed."
    local project=$APPPAD_MODULE flag scheme config dest sdk_name udid sim="" derived app bundle name i s list provision
    [ -n "$project" ] && [ -e "$root/$project" ] || fail "No Xcode project ($project)."
    case $project in *.xcworkspace) flag=-workspace ;; *) flag=-project ;; esac
    case $device in
        sim:*) udid=${device#sim:}; sim=1; dest="platform=iOS Simulator,id=$udid"; sdk_name=iphonesimulator ;;
        ios:*) udid=${device#ios:}; dest="platform=iOS,id=$udid"; sdk_name=iphoneos ;;
        *) fail "Choose an iPhone, an iPad or a simulator in AppPad's device menu." ;;
    esac
    name=${APPPAD_DEVICE_NAME:-$udid}
    scheme=$APPPAD_IOS_SCHEME
    if [ -z "$scheme" ]; then
        list=$(mktemp "${TMPDIR:-/tmp}/apppad-schemes.XXXXXX")
        xcodebuild -list -json $flag "$root/$project" >"$list" 2>/dev/null
        i=0
        while s=$(plutil -extract "${flag#-}.schemes.$i" raw -o - "$list" 2>/dev/null); do
            [ -n "$scheme" ] || scheme=$s
            [ "$s" = "$(basename "${project%.*}")" ] && scheme=$s
            i=$((i + 1))
        done
        rm -f "$list"
        [ -n "$scheme" ] || fail "No scheme in $project: share one in Xcode (Manage Schemes), or set APPPAD_IOS_SCHEME."
    fi
    config=${APPPAD_IOS_CONFIGURATION:-Debug}
    derived="$HOME/Library/Caches/AppPad/DerivedData/$(printf %s "$root/$project" | shasum | cut -c1-12)"
    mkdir -p "$derived"
    if [ -n "$sim" ]; then
        xcrun simctl boot "$udid" >/dev/null 2>&1
        open -a Simulator --args -CurrentDeviceUDID "$udid"
    fi
    # Build scripts in the project (a Kotlin framework built by Gradle) see the Java that Xcode
    # would give them, not Android Studio's.
    if [ -n "$user_java_home" ]; then export JAVA_HOME="$user_java_home"; else unset JAVA_HOME; fi
    # A device build may need Xcode to create or update its provisioning profile.
    provision=-allowProvisioningUpdates
    [ -n "$sim" ] && provision=""
    bold "▶ xcodebuild $scheme ($config) → $name"
    set -o pipefail
    xcodebuild $flag "$root/$project" -scheme "$scheme" -configuration "$config" -destination "$dest" \
        -derivedDataPath "$derived" $provision build 2>&1 | tee "$derived.log" | xcode_filter || {
        # The short output can miss the cause (a script phase, a full disk): show the end of the full log.
        dim "The end of the build log:"
        tail -n 25 "$derived.log"
        show_file "$derived.log"
        fail "Build failed."
    }
    set +o pipefail
    app=$(ls -dt "$derived/Build/Products/$config-$sdk_name/"*.app 2>/dev/null | head -n 1)
    [ -n "$app" ] || fail "Built, but no .app in $derived/Build/Products/$config-$sdk_name."
    bundle=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Info.plist" 2>/dev/null)
    bold "▶ Installing $(basename "$app") on $name"
    if [ -n "$sim" ]; then
        xcrun simctl bootstatus "$udid" -b >/dev/null 2>&1
        xcrun simctl install "$udid" "$app" || fail "Install failed."
        ok "Launched $bundle on $name in ${SECONDS}s"
        trap 'xcrun simctl terminate "$udid" "$bundle" >/dev/null 2>&1; printf "\n"; dim "Stopped $bundle."; exit 0' HUP INT TERM
        xcrun simctl launch --console-pty --terminate-running-process "$udid" "$bundle"
    else
        xcrun devicectl device install app --device "$udid" "$app" >/dev/null || fail "Install failed (is the iPhone unlocked and trusted?)."
        ok "Installed $bundle on $name in ${SECONDS}s"
        xcrun devicectl device process launch --device "$udid" --terminate-existing --console "$bundle"
    fi
}

# ── Desktop ───────────────────────────────────────────────────────────────────────────────────

do_desktop() {
    local action=$1 kind=$2 dir out f
    if [ "$kind" = node ]; then
        shift 2
        node_script "$@"
        return
    fi
    module=":${APPPAD_MODULE#:}"
    dir=$(module_dir "$module")
    if [ "$action" = run ]; then
        bold "▶ $module:run → ${APPPAD_DEVICE_NAME:-this computer}"
        gradlew "$module:run" || fail "Run failed."
        return
    fi
    bold "▶ $module:packageDistributionForCurrentOS"
    gradlew "$module:packageDistributionForCurrentOS" || fail "Packaging failed."
    out="$dir/build/compose/binaries/main"
    ok "Packaged in ${SECONDS}s"
    find "$out" -maxdepth 2 -type f \( -name '*.dmg' -o -name '*.pkg' -o -name '*.msi' -o -name '*.exe' -o -name '*.deb' -o -name '*.rpm' \) 2>/dev/null |
        while read -r f; do show_file "$f"; done
    show_folder "$out"
}

# ── Web ───────────────────────────────────────────────────────────────────────────────────────

do_web() {
    local action=$1 kind=$2 target=$3 dir init out
    if [ "$kind" = node ]; then
        shift 2
        if [ "$action" = run ]; then
            set -o pipefail
            node_script "$@" 2>&1 | open_when_served
        else
            node_script "$@" || fail "Build failed."
            ok "Built in ${SECONDS}s"
            for out in dist build out .next .output; do
                [ -d "$out" ] && { show_folder "$PWD/$out"; break; }
            done
        fi
        return
    fi
    module=":${APPPAD_MODULE#:}"
    dir=$(module_dir "$module")
    if [ "$action" = build ]; then
        bold "▶ $module:${target}BrowserDistribution"
        gradlew "$module:${target}BrowserDistribution" || fail "Build failed."
        ok "Built in ${SECONDS}s"
        out=$(ls -d "$dir/build/dist/$target/productionExecutable" 2>/dev/null)
        [ -n "$out" ] && show_folder "$out"
        return
    fi
    # The dev server opens the default browser itself; AppPad opens the chosen one instead.
    init=$(mktemp "${TMPDIR:-/tmp}/apppad-web.XXXXXX")
    trap 'rm -f "$init"' EXIT
    cat >"$init" <<'GRADLE'
// The Kotlin plugin sets the dev server up after the tasks are created: change it once the
// task graph is ready, before anything runs.
gradle.taskGraph.whenReady { graph ->
    graph.allTasks.findAll { it.class.name.contains('KotlinWebpack') }.each { t ->
        try {
            def server = t.devServerProperty.getOrNull()
            if (server != null) {
                server.open = false
                t.devServerProperty.set(server)
            }
        } catch (Throwable ignored) {
        }
    }
}
GRADLE
    bold "▶ $module:${target}BrowserDevelopmentRun → ${device#browser:}"
    set -o pipefail
    gradlew --init-script "$init" --console=plain "$module:${target}BrowserDevelopmentRun" 2>&1 | open_when_served ||
        fail "The dev server stopped."
}

# ── Sync ──────────────────────────────────────────────────────────────────────────────────────

do_sync() {
    local step pm dir
    [ $# -gt 0 ] || fail "Nothing to sync in $root."
    for step in "$@"; do
        case $step in
            gradle) do_gradle_sync ;;
            node:*)
                pm=${step#node:}
                dir=${pm#*:}
                pm=${pm%%:*}
                [ "$dir" = "$pm" ] && dir=.
                command -v "$pm" >/dev/null || fail "$pm is not on PATH."
                bold "▶ $pm install ($dir)"
                (cd "$root/$dir" && "$pm" install) || fail "$pm install failed."
                ;;
            pods:*)
                dir=${step#pods:}
                command -v pod >/dev/null || fail "CocoaPods is not installed (pod)."
                bold "▶ pod install ($dir)"
                (cd "$root/$dir" && pod install) || fail "pod install failed."
                ;;
            swift:*)
                dir=${step#swift:}
                bold "▶ swift package resolve ($dir)"
                (cd "$root/$dir" && swift package resolve) || fail "swift package resolve failed."
                ;;
            cargo)
                bold "▶ cargo fetch"
                cargo fetch || fail "cargo fetch failed."
                ;;
            *) warn "Unknown sync step $step" ;;
        esac
    done
    ok "Synced in ${SECONDS}s"
}

case "$platform $2" in
    "android run") do_android_run "$3" ;;
    "android bundle") do_android_build bundle "$3" ;;
    "android apk") do_android_build apk "$3" ;;
    "ios run") do_ios_run ;;
    "desktop run" | "desktop package") shift; do_desktop "$@" ;;
    "web run" | "web build") shift; do_web "$@" ;;
    sync*) shift; do_sync "$@" ;;
    *) fail "Usage: apppad.sh android|ios|desktop|web ACTION … | sync STEP…" ;;
esac
