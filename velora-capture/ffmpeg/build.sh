#!/usr/bin/env bash
# Builds velora-ffmpeg.exe: ffmpeg with only what Velora Capture needs, so that it takes a few megabytes instead
# of two hundred. Run it in the UCRT64 shell of MSYS2 (https://www.msys2.org), with these packages:
#
#   pacman -S --needed make diffutils tar xz nasm mingw-w64-ucrt-x86_64-{gcc,cmake,ninja,pkgconf,nasm,x264,ffnvcodec-headers,amf-headers}
#
#   ./build.sh [folder for the temporary files]
set -euo pipefail

version=9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
x265=4.2
x265_sha256=40b1ea0453e0309f0eba934e0ddf533f8f6295966679e8894e8f1c1c8d5e1210
here=$(cd "$(dirname "$0")" && pwd)
work=${1:-$(mktemp -d)}
mkdir -p "$work" && cd "$work"

# The packaged x265 carries three depths of colour, which takes three times as much. Screens have one.
[ -f x265_$x265.tar.gz ] || curl -fLO https://bitbucket.org/multicoreware/x265_git/downloads/x265_$x265.tar.gz
echo "$x265_sha256  x265_$x265.tar.gz" | sha256sum -c -
rm -rf x265_$x265 && tar xf x265_$x265.tar.gz
# It only reads its own version when there is a git, although it does not call it.
cmake -G Ninja -DGIT_EXECUTABLE="$(cygpath -m /usr/bin/true.exe)" -S x265_$x265/source -B x265_$x265/made -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$work/x265" \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DENABLE_SHARED=OFF -DENABLE_CLI=OFF -DHIGH_BIT_DEPTH=OFF
cmake --build x265_$x265/made --target install -j"${JOBS:-$(nproc)}"
# It asks for the libgcc that is a DLL, which only those who have a compiler have.
sed -i 's/-lgcc_s\b//g' "$work/x265/lib/pkgconfig/x265.pc"
export PKG_CONFIG_PATH="$work/x265/lib/pkgconfig"

tarball=ffmpeg-$version.tar.xz
[ -f $tarball ] || curl -fLO https://ffmpeg.org/releases/$tarball
echo "$sha256  $tarball" | sha256sum -c -
rm -rf ffmpeg-$version && tar xf $tarball && cd ffmpeg-$version

./configure \
    --arch=x86_64 --target-os=mingw32 --pkg-config-flags=--static --extra-libs=-lstdc++ \
    --extra-cflags="-I$work/x265/include" --extra-ldflags="-static -L$work/x265/lib" \
    --disable-everything --disable-autodetect --disable-doc --disable-debug --disable-network \
    --disable-ffplay --disable-ffprobe --disable-avdevice \
    --enable-gpl --enable-version3 --enable-libx264 --enable-libx265 \
    --enable-ffnvcodec --enable-nvenc --enable-amf --enable-mediafoundation \
    --enable-encoder=libx264,libx265,h264_nvenc,hevc_nvenc,h264_amf,hevc_amf,h264_mf,hevc_mf,aac,rawvideo \
    --enable-decoder=rawvideo,pcm_f32le,h264,hevc,aac \
    --enable-parser=h264,hevc,aac \
    --enable-demuxer=rawvideo,pcm_f32le,mov \
    --enable-muxer=mp4,null,rawvideo \
    --enable-protocol=file,pipe \
    --enable-filter=scale,format,fps,null,anull,aresample,aformat \
    --enable-bsf=extract_extradata,h264_mp4toannexb,hevc_mp4toannexb,aac_adtstoasc \
    || { tail -40 ffbuild/config.log; exit 1; }
make -j"${JOBS:-$(nproc)}" ffmpeg.exe
strip ffmpeg.exe

# With any other, it would only start on this computer.
if objdump -p ffmpeg.exe | sed -n 's/.*DLL Name: //p' | grep -viE '^(advapi32|bcrypt|gdi32|kernel32|mf|mfplat|ole32|psapi|shell32|user32|api-ms-win-crt-[a-z0-9-]+)\.dll$'; then
    echo 'It needs something that does not come with Windows' >&2
    exit 1
fi

cp ffmpeg.exe "$here/velora-ffmpeg.exe"
cat "$here/license-head.txt" COPYING.GPLv3 > "$here/velora-ffmpeg-license.txt"
ls -l "$here/velora-ffmpeg.exe"
