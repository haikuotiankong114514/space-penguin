Space Penguin for macOS · 开源组件与许可

Space Penguin 核心与图标
上游项目 https://github.com/PlepperGuy/space-penguin
版本 0.3.0，提交 9063f2f2b26b211b1048ba37380ec7ade96f0ba9。
本次移植修改了设备通信、协议解析和配置编解码，增加了 macOS 前端和命令桥接程序。
原作者的 MIT 许可和版权声明见 Space-Penguin-MIT.txt。

USB 库
penguin-bridge 通过 rusb 和 libusb1-sys 静态链接 libusb 1.0.27。
libusb C 库采用 GNU LGPL 2.1 或更高版本。详见 libusb-LGPL-2.1.txt
和 libusb-AUTHORS.txt。Rust 接口包本身采用 MIT 许可。
此处随附的 libusb1-sys-0.7.0.crate 包含本次使用的 libusb 完整构建源码、
头文件和构建脚本。下文说明如何修改并重新链接它。
https://github.com/libusb/libusb

HIDAPI 0.15.0 的 macOS C 实现采用其 BSD 许可选项，见 HIDAPI-BSD.txt。
对应的 Rust 绑定 hidapi 2.6.7 采用 MIT 许可。
https://github.com/libusb/hidapi

Rust 组件
Rust-crates.txt 列出 macOS 构建所用的 31 个第三方 Rust 包及其许可文本，
包括编译时依赖。具体版本和校验值见工程中的 mac/Bridge/Cargo.lock。
Rust-std-notices.zip 收录本次构建工具链 Rust 1.101.0 的标准库版权说明及许可。

修改并重新链接 libusb
本应用允许用户根据 LGPL 的条款自行修改、重新链接库，并为调试此类修改进行逆向工程。
请在随附工程源码的副本中操作。使用 Xcode、Rust 和 Cargo，首次获取其他
Cargo 依赖时可能需要联网。以下命令从工程根目录运行。

1. 检查原始包并将其解压到工程副本中的 mac/Bridge 目录。

    cd mac/Bridge
    shasum -a 256 ../Resources/Licenses/libusb1-sys-0.7.0.crate
    tar -xzf ../Resources/Licenses/libusb1-sys-0.7.0.crate

原始包的 SHA-256 为
da050ade7ac4ff1ba5379af847a10a10a8e284181e060105bf8d86960ce9ce0f

2. 根据需要修改 libusb1-sys-0.7.0/libusb/libusb 下的 C 源文件。
如果增减了编译单元，请同步更新 libusb1-sys-0.7.0/build.rs。
在 mac/Bridge/Cargo.toml 末尾追加以下两行，仅需操作一次。

    [patch.crates-io]
    libusb1-sys = { path = "libusb1-sys-0.7.0" }

3. 在 mac/Bridge 中先更新锁文件并确认 Cargo 选用了本地源码，再重建应用。

    cargo build --release
    cargo tree -i libusb1-sys
    cd ..
    ./build.sh

更改 C 文件后如需强制重建，请先在 mac/Bridge 中运行
cargo clean -p libusb1-sys --release，再重复第 3 步。
