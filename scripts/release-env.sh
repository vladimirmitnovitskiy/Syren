# Общие настройки выпуска: убирает из программ пути к папкам того, кто собирает.
_root=$PWD
export PATH="$HOME/.cargo/bin:$PATH"
export RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=cargo --remap-path-prefix=$HOME/.rustup=rustup --remap-path-prefix=$_root=syren"
export CFLAGS="-ffile-prefix-map=$HOME/.cargo=cargo -ffile-prefix-map=$_root=syren"
unset _root
