# Окружение для сборки под Android: source scripts/android-env.sh
export PATH="$HOME/.cargo/bin:$PATH"
export JAVA_HOME="${JAVA_HOME:-$HOME/Android/jdk-21}"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export NDK_HOME="${NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}"
_llvm="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64"
export LIBCLANG_PATH="$_llvm/lib"
for _t in aarch64_linux_android armv7_linux_androideabi x86_64_linux_android i686_linux_android; do
  export "BINDGEN_EXTRA_CLANG_ARGS_$_t=--target=$(echo $_t | tr _ - | sed s/x86-64/x86_64/)26 --sysroot=$_llvm/sysroot -isystem $(ls -d "$_llvm"/lib/clang/*/include | tail -1)"
done
unset _llvm _t
