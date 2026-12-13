#!/bin/zsh
# Build the Android client: Rust JNI library (arm64 + x86_64) + APK.
#   scripts/build_android.sh [debug|release]   -> dist/android/yansi-<version>.apk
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
export CC_aarch64_linux_android=$BIN/aarch64-linux-android$API-clang
export CC_x86_64_linux_android=$BIN/x86_64-linux-android$API-clang
export AR_aarch64_linux_android=$BIN/llvm-ar
export AR_x86_64_linux_android=$BIN/llvm-ar
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
cd "$ROOT"
JNI=android/app/src/main/jniLibs
for t in aarch64-linux-android:arm64-v8a x86_64-linux-android:x86_64; do
  triple=${t%%:*}; abi=${t##*:}
  cargo build --release -p yansi-android --target $triple 2>&1 | grep -E "^(error|warning)" -A6 || true
  mkdir -p $JNI/$abi
  cp target/$triple/release/libyansi.so $JNI/$abi/
  $BIN/llvm-strip $JNI/$abi/libyansi.so
done
cd android
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}
echo "sdk.dir=$SDK" > local.properties
TASK=assembleRelease; [[ $MODE == debug ]] && TASK=assembleDebug
./gradlew -q $TASK
V=$(grep -m1 'versionName' app/build.gradle.kts | sed -E 's/.*"(.*)".*/\1/')
mkdir -p "$ROOT/dist/android"
cp app/build/outputs/apk/$MODE/app-$MODE.apk "$ROOT/dist/android/yansi-$V.apk"
echo "built dist/android/yansi-$V.apk"
