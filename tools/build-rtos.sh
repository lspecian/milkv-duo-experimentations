#!/bin/bash
# Build FreeRTOS for the Duo's second core (cvirtos.bin) from the sparse SDK checkout (tag v1.1.4).
# No Ninja: uses Unix Makefiles. Output: sdk/freertos/cvitek/install/bin/cvirtos.bin
set -e
R="$(cd "$(dirname "$0")/.." && pwd)"
S="$R/sdk"
export PATH="$R/toolchain/host-tools/gcc/riscv64-elf-x86_64/bin:$PATH"
export BUILD_PATH="$S/build" MV_BOARD=milkv-duo-sd DDR_64MB_SIZE=y PROJECT_FULLNAME=cv1800b_milkv_duo_sd
# board config + memory map the SDK's full build would generate
if [ ! -f "$BUILD_PATH/.config" ]; then
  cp "$BUILD_PATH/boards/cv180x/cv1800b_milkv_duo_sd/cv1800b_milkv_duo_sd_defconfig" "$BUILD_PATH/.config"
  printf 'CONFIG_BOARD="cv1800b_milkv_duo_sd"\nCONFIG_CHIP_ARCH_cv180x=y\n' >> "$BUILD_PATH/.config"
fi
O="$BUILD_PATH/output/$PROJECT_FULLNAME"; mkdir -p "$O"
for t in h conf ld; do python3 "$BUILD_PATH/scripts/mmap_conv.py" --type $t \
  "$BUILD_PATH/boards/cv180x/cv1800b_milkv_duo_sd/memmap.py" "$O/cvi_board_memmap.$t" >/dev/null; done
cd "$S/freertos/cvitek"
sed -e 's/-G Ninja/-G "Unix Makefiles"/' -e 's/ -- -v$//' build_cv180x.sh > build_cv180x_make.sh
chmod +x build_cv180x_make.sh
rm -rf build install
# Make writes cvirtos.map next to main/, the install step expects it one level up
./build_cv180x_make.sh > "$R/sdk/rtos-build.log" 2>&1 || {
  cp build/task/main/cvirtos.map build/task/
  (cd build/task && cmake --build . --target install && cmake --build . --target cvirtos.bin) >> "$R/sdk/rtos-build.log" 2>&1; }
ls -l install/bin/cvirtos.bin
