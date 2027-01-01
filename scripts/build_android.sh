#!/bin/zsh
# Build the Android client: Rust JNI library (arm64, armv7, x86_64) + APK or AAB.
#   scripts/build_android.sh [release|debug]   -> dist/android/yansi-<version>.apk  (github flavor, self-updating)
#   scripts/build_android.sh play              -> dist/android/yansi-<version>-play.aab  (Google Play flavor)
#   scripts/build_android.sh playdebug         -> dist/android/yansi-<version>-play-debug.apk
set -euo pipefail
ROOT=${0:a:h:h}
MODE=${1:-release}
export PATH=/opt/homebrew/opt/rustup/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
SDK=${ANDROID_HOME:-$HOME/Library/Android/sdk}
NDK=${ANDROID_NDK_HOME:-$(ls -d $SDK/ndk/* | sort -V | tail -1)}
BIN=$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin
API=26
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$BIN/aarch64-linux-android$API-clang
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER=$BIN/x86_64-linux-android$API-clang
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER=$BIN/armv7a-linux-androideabi$API-clang
export CC_armv7_linux_androideabi=$BIN/armv7a-linux-androideabi$API-clang
export AR_armv7_linux_androideabi=$BIN/llvm-ar
export CC_aarch64_linux_android=$BIN/aarch64-linux-android$API-clang
export CC_x86_64_linux_android=$BIN/x86_64-linux-android$API-clang
export AR_aarch64_linux_android=$BIN/llvm-ar
export AR_x86_64_linux_android=$BIN/llvm-ar
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
cd "$ROOT"
JNI=android/app/src/main/jniLibs
# YANSI_ABIS=arm64-v8a builds only that one (quick tests).
for t in aarch64-linux-android:arm64-v8a armv7-linux-androideabi:armeabi-v7a x86_64-linux-android:x86_64; do
  triple=${t%%:*}; abi=${t##*:}
  [[ -n ${YANSI_ABIS:-} && " $YANSI_ABIS " != *" $abi "* ]] && continue
  # Stop on a build error: an old libyansi.so must never end up in the app.
  LOG=$(mktemp -t yansi-android)
  if ! cargo build --release -p yansi-android --target $triple >$LOG 2>&1; then
    grep -E "^error" -A8 $LOG || tail -30 $LOG; echo "ERROR: Rust build for $triple failed"; exit 1
  fi
  grep -E "^warning" -A6 $LOG || true; rm -f $LOG
  mkdir -p $JNI/$abi
  cp target/$triple/release/libyansi.so $JNI/$abi/
  $BIN/llvm-strip $JNI/$abi/libyansi.so
done
cd android
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}
echo "sdk.dir=$SDK" > local.properties
V=$(grep -m1 'versionName' app/build.gradle.kts | sed -E 's/.*"(.*)".*/\1/')
mkdir -p "$ROOT/dist/android"
case $MODE in
  play)
    ./gradlew -q bundlePlayRelease
    cp app/build/outputs/bundle/playRelease/app-play-release.aab "$ROOT/dist/android/yansi-$V-play.aab"
    cp app/build/outputs/bundle/playRelease/app-play-release.aab "$ROOT/dist/android/yansi-play.aab"  # stable name for upload_to_playstore.py
    echo "built dist/android/yansi-$V-play.aab"; exit 0 ;;
  playdebug)
    ./gradlew -q assemblePlayDebug
    cp app/build/outputs/apk/play/debug/app-play-debug.apk "$ROOT/dist/android/yansi-$V-play-debug.apk"
    echo "built dist/android/yansi-$V-play-debug.apk"; exit 0 ;;
  debug) ./gradlew -q assembleGithubDebug ;;
  *) ./gradlew -q assembleGithubRelease ;;
esac
cp app/build/outputs/apk/github/$MODE/app-github-$MODE.apk "$ROOT/dist/android/yansi-$V.apk"
# AGP drops the v1 (JAR) signature for minSdk >= 24; some phone installers still want it and
# report a v2-only APK as "invalid". Re-sign with v1 + v2 + v3 (password via env, never argv).
if [[ $MODE == release && -f keystore.properties ]]; then
  BT=$(ls -d $SDK/build-tools/* | sort -V | tail -1)
  KS=$(grep -E '^storeFile=' keystore.properties | cut -d= -f2-)
  [[ $KS == /* ]] || KS="app/$KS"
  YANSI_KSP=$(grep -E '^storePassword=' keystore.properties | cut -d= -f2-) \
  YANSI_KP=$(grep -E '^keyPassword=' keystore.properties | cut -d= -f2-) \
  $BT/apksigner sign --ks "$KS" --ks-key-alias "$(grep -E '^keyAlias=' keystore.properties | cut -d= -f2-)" \
    --ks-pass env:YANSI_KSP --key-pass env:YANSI_KP \
    --v1-signing-enabled true --v2-signing-enabled true --v3-signing-enabled true \
    "$ROOT/dist/android/yansi-$V.apk"
  rm -f "$ROOT/dist/android/yansi-$V.apk.idsig"
  $BT/apksigner verify "$ROOT/dist/android/yansi-$V.apk"
fi
echo "built dist/android/yansi-$V.apk"
