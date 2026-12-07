# ios/Flutter

此目录下的 `Generated.xcconfig`、`Debug.xcconfig`、`Release.xcconfig`、
`podhelper.rb` 等文件由 Flutter 工具链在 `flutter pub get` /
`flutter create --platforms=ios .` 时生成，**不提交**（见 `ios/.gitignore`）。

首次在 macOS 上初始化：

```bash
cd apps/mobile
flutter create --platforms=ios .   # 生成 Runner.xcodeproj、storyboard 与本目录配置
flutter pub get
cd ios && pod install && cd ..
```

`Generated.xcconfig` 里的 `FLUTTER_ROOT` / `FLUTTER_APPLICATION_PATH` 是
`ios/Podfile` 定位 Flutter SDK 与 `.ios/Flutter/podhelper.rb` 的依据，缺失时
`pod install` 会直接报错。
