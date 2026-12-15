# Android v2 源码原样平移入库清单（ADR-007）

> 本清单由平移校验脚本生成：源树 `wxlike-audit` 只读，目标工作树 `wt/android-v2`（分支 `p2/android-v2`）。

## 0. 平移元信息

| 项 | 值 |
| --- | --- |
| 目标工作树 | `/home/user/Doubao/chats/38455306599034882/wt/android-v2`（分支 `p2/android-v2`，基线 `origin/main@9fe3a6d`，0.4.3） |
| 来源树（只读） | `/home/user/Doubao/chats/38455306599034882/wxlike-audit`（HEAD `7e0ec8f` = 0.4.1；工作区 2 modified + 15 untracked） |
| 生成时间 | 2026-12-11 15:15:11  |
| 导入文件总数 | 46（2 个 M 文件工作区版本 + 32 个 v2 kt + 1 个测试 kt + 11 份设计文档） |
| 平移原则 | 原样复制、不重构 v2；不复制 `.kotlin/`、`build/`、`.gradle/` 等构建产物；旧 `apps/mobile-android/.../ui/` 树保留不删；不 push |

**数量核对说明**：任务简述称 10 份 `docs/ui-v*.md`，源树实际为 **11 份**（ui-v2 4 份 + ui-v3 5 份 + ui-v4 2 份），均为 untracked，按“原样平移”全部导入，未做取舍。

**版本号观察（非修正）**：原样复制的 `app/build.gradle.kts` 中 `versionCode = 4` / `versionName = "0.2.2-ui"` 为用户 WIP 工作区版本；ADR-007 要求原样平移，本次未顺手 bump 到 main 的 0.4.3，版本统一留待后续发布 PR。

## 1. 逐文件 sha256 对照表

说明：源 sha256 取自只读源树 `wxlike-audit` 工作区文件；目标 sha256 取自 `wt/android-v2` 入库文件（复制后、提交前）。源树只读且复制后未回写，故“源 sha256”即复制时刻 sha256。若复制后为编译通过做过最小修正，目标 sha256 会与源不同，并在第 3 节逐条登记。

| # | 仓库相对路径 | 来源 | 字节数 | 源 sha256（wxlike-audit） | 目标 sha256（wt/android-v2） | 一致性 |
| --- | --- | --- | ---: | --- | --- | --- |
| 1 | `apps/mobile-android/app/build.gradle.kts` | wxlike-audit 工作区版本（相对其 HEAD 7e0ec8f 为 modified） | 5100 | `a669395effa2944e2dfb96674ed07308a98c21bbfe551361b0e3edae89f27cd8` | `a669395effa2944e2dfb96674ed07308a98c21bbfe551361b0e3edae89f27cd8` | 一致 |
| 2 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/MainActivity.kt` | wxlike-audit 工作区版本（相对其 HEAD 7e0ec8f 为 modified） | 1208 | `988972789bdf7255f00c356fb2037cb1e2bd54788740c7cfa4ec8672790179cb` | `988972789bdf7255f00c356fb2037cb1e2bd54788740c7cfa4ec8672790179cb` | 一致 |
| 3 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/WxNav.kt` | wxlike-audit 未跟踪文件（untracked） | 8949 | `ca317a3435603ac4deac35e3bdd83e314230c2ebb4559d733392a6815e0739b4` | `ca317a3435603ac4deac35e3bdd83e314230c2ebb4559d733392a6815e0739b4` | 一致 |
| 4 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/WxTheme.kt` | wxlike-audit 未跟踪文件（untracked） | 13877 | `aa5c3d0009e702b88dabc3f373951684f9b5d200ed99b7f5d0bea3031cbae99f` | `aa5c3d0009e702b88dabc3f373951684f9b5d200ed99b7f5d0bea3031cbae99f` | 一致 |
| 5 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxBrandIcons.kt` | wxlike-audit 未跟踪文件（untracked） | 14830 | `97eed541362837b324e6f37390ef769501df3d3a073b43cba80dd8094b3e9d58` | `97eed541362837b324e6f37390ef769501df3d3a073b43cba80dd8094b3e9d58` | 一致 |
| 6 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxButtons.kt` | wxlike-audit 未跟踪文件（untracked） | 25296 | `fa4adea5c6430902358de3c901da78dfaddd26bfb76d0d090bf4fd1715afc307` | `fa4adea5c6430902358de3c901da78dfaddd26bfb76d0d090bf4fd1715afc307` | 一致 |
| 7 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxChat.kt` | wxlike-audit 未跟踪文件（untracked） | 16076 | `44144ab2387f74c165a6f908d6b32ebd954959ca8bab2d033a1eceebc2b5e62a` | `44144ab2387f74c165a6f908d6b32ebd954959ca8bab2d033a1eceebc2b5e62a` | 一致 |
| 8 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxComponents.kt` | wxlike-audit 未跟踪文件（untracked） | 34972 | `6eaaf8f4227fada6d7665fe717fb2151f3f01cff6fa808517f50a5a3a26f056e` | `6eaaf8f4227fada6d7665fe717fb2151f3f01cff6fa808517f50a5a3a26f056e` | 一致 |
| 9 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxIcons.kt` | wxlike-audit 未跟踪文件（untracked） | 53694 | `6774432dd55eb25c2563d04b5e32a886f55300b76b669cf6bea39f651ed5a2ff` | `6774432dd55eb25c2563d04b5e32a886f55300b76b669cf6bea39f651ed5a2ff` | 一致 |
| 10 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxIconsV4.kt` | wxlike-audit 未跟踪文件（untracked） | 12443 | `53d02b92cdc92aa30908349a933fbcfbd0b6307a12035813bbff9908b4db86d4` | `53d02b92cdc92aa30908349a933fbcfbd0b6307a12035813bbff9908b4db86d4` | 一致 |
| 11 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxSettings.kt` | wxlike-audit 未跟踪文件（untracked） | 13430 | `f1db1163425d951d8b244aefee962ee42764d8875a1b9cf9e8d648407bb5fa80` | `f1db1163425d951d8b244aefee962ee42764d8875a1b9cf9e8d648407bb5fa80` | 一致 |
| 12 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/data/WxMock.kt` | wxlike-audit 未跟踪文件（untracked） | 13266 | `7976257f947c06ea7bb685bd3f9a98571f0268f9343cbd1b18b0939f73bf12b7` | `7976257f947c06ea7bb685bd3f9a98571f0268f9343cbd1b18b0939f73bf12b7` | 一致 |
| 13 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/AccountSecurityPage.kt` | wxlike-audit 未跟踪文件（untracked） | 4732 | `9148cb961ac119da2dc0ef8fceff88dc8ac256da4342a0117957ec2af646c26c` | `9148cb961ac119da2dc0ef8fceff88dc8ac256da4342a0117957ec2af646c26c` | 一致 |
| 14 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/AvCallSettingsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 3727 | `7f27a5c8f21d20bad9d6b9cf7cdb63d2846fd3b7cc07d3e94bf56f6fa9a50e2e` | `7f27a5c8f21d20bad9d6b9cf7cdb63d2846fd3b7cc07d3e94bf56f6fa9a50e2e` | 一致 |
| 15 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/ChatHistoryPage.kt` | wxlike-audit 未跟踪文件（untracked） | 9314 | `10d712c51b282a4d04ae04ee3718cfc12aa501b1c14b665ab5c8703e1b811328` | `10d712c51b282a4d04ae04ee3718cfc12aa501b1c14b665ab5c8703e1b811328` | 一致 |
| 16 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/ChatSettingsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 5735 | `63d82328f534ea4263cb3a668886e614413393d83ec244daf982a746e8ca1e27` | `63d82328f534ea4263cb3a668886e614413393d83ec244daf982a746e8ca1e27` | 一致 |
| 17 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/ChatsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 22744 | `7bfde42048ab62f816117dcb0546b2707bdd8771b385a1e294455123608ccea1` | `7bfde42048ab62f816117dcb0546b2707bdd8771b385a1e294455123608ccea1` | 一致 |
| 18 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/DisplaySettingsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 1960 | `bf9d37145927343ff26eba310c1dce3670658d7567a4171e167f6937f2954e9b` | `bf9d37145927343ff26eba310c1dce3670658d7567a4171e167f6937f2954e9b` | 一致 |
| 19 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/FriendPermissionsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 5242 | `c3b126460f06b7c7315f3bb0785a296c9ed96997c1a98711a3c525a59ac14f04` | `c3b126460f06b7c7315f3bb0785a296c9ed96997c1a98711a3c525a59ac14f04` | 一致 |
| 20 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/GroupInfoPage.kt` | wxlike-audit 未跟踪文件（untracked） | 7854 | `1fbb5a152294598598efc6fed7f0c78e441a049919993b7096d4b50f3c468e98` | `1fbb5a152294598598efc6fed7f0c78e441a049919993b7096d4b50f3c468e98` | 一致 |
| 21 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/MePage.kt` | wxlike-audit 未跟踪文件（untracked） | 7627 | `d18a7a1818a7edc410e981bed014f2d50633ab9a8ceea455e2c8e99ff316ff8f` | `d18a7a1818a7edc410e981bed014f2d50633ab9a8ceea455e2c8e99ff316ff8f` | 一致 |
| 22 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/MoreSettingsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 2380 | `2cd8a773a0a3f753de67e70c7e80b5ec8030f994d41e0950d295ca7750076406` | `2cd8a773a0a3f753de67e70c7e80b5ec8030f994d41e0950d295ca7750076406` | 一致 |
| 23 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/NotificationSettingsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 3294 | `e2427e1c83528157b0eabf35f2eac161bab51e5ec07c8fa09ef56497beb4a04c` | `e2427e1c83528157b0eabf35f2eac161bab51e5ec07c8fa09ef56497beb4a04c` | 一致 |
| 24 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/chat/ChatPageScreen.kt` | wxlike-audit 未跟踪文件（untracked） | 61118 | `fdb260689b0166f77e136882914c5fb0a1f4d67f3a29c624b64628ca1c018094` | `fdb260689b0166f77e136882914c5fb0a1f4d67f3a29c624b64628ca1c018094` | 一致 |
| 25 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesB.kt` | wxlike-audit 未跟踪文件（untracked） | 25478 | `5fe065b92b899f7cc3ab53e8b9520e2369f3c1a068acaf603bbfe0d59ad42032` | `5fe065b92b899f7cc3ab53e8b9520e2369f3c1a068acaf603bbfe0d59ad42032` | 一致 |
| 26 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesC.kt` | wxlike-audit 未跟踪文件（untracked） | 23311 | `6bef6293e2a4228befb552438da94cd742ed163f21947aeed23adad634f42a82` | `6bef6293e2a4228befb552438da94cd742ed163f21947aeed23adad634f42a82` | 一致 |
| 27 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/原D合集.kt` | wxlike-audit 未跟踪文件（untracked） | 66025 | `c6e805faff9ac26b9eb7b22ef4ffbd8dcac5d150016d560836060b6fb91c1604` | `c6e805faff9ac26b9eb7b22ef4ffbd8dcac5d150016d560836060b6fb91c1604` | 一致 |
| 28 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesE.kt` | wxlike-audit 未跟踪文件（untracked） | 30912 | `b218215ccfa2ba909f55f4d7a447b02d027a9d85ca5f2ab1bf6c627952b3f159` | `b218215ccfa2ba909f55f4d7a447b02d027a9d85ca5f2ab1bf6c627952b3f159` | 一致 |
| 29 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesF.kt` | wxlike-audit 未跟踪文件（untracked） | 23429 | `8c73b86a30161f5199889ea2fcc44e4e2ce5009ef14ed14b0bcc12ed9896d3bd` | `8c73b86a30161f5199889ea2fcc44e4e2ce5009ef14ed14b0bcc12ed9896d3bd` | 一致 |
| 30 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PaymentChatPage.kt` | wxlike-audit 未跟踪文件（untracked） | 18731 | `f384b4dab9bf7a7d812a341cb7c4abbac502e3aef99db38bc693b7c8622e4612` | `f384b4dab9bf7a7d812a341cb7c4abbac502e3aef99db38bc693b7c8622e4612` | 一致 |
| 31 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PrivacyPermissionsPage.kt` | wxlike-audit 未跟踪文件（untracked） | 2791 | `2158a602b792002fa45f7c6b22c2aff4316270b625f9bbb012f3acb5d32466b0` | `2158a602b792002fa45f7c6b22c2aff4316270b625f9bbb012f3acb5d32466b0` | 一致 |
| 32 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/ProfileEditPage.kt` | wxlike-audit 未跟踪文件（untracked） | 6638 | `6790629dbd698cc1ac6f97ee05c0a972935e41ff845d699e47416397a0ff7641` | `6790629dbd698cc1ac6f97ee05c0a972935e41ff845d699e47416397a0ff7641` | 一致 |
| 33 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/SettingsOtherPage.kt` | wxlike-audit 未跟踪文件（untracked） | 1739 | `9bda402becf9c6f67e73a25a5fd2b2b5b57cff6798360c441c18056efb3b1053` | `9bda402becf9c6f67e73a25a5fd2b2b5b57cff6798360c441c18056efb3b1053` | 一致 |
| 34 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt` | wxlike-audit 未跟踪文件（untracked） | 9797 | `35f6b03a91bd37c0d134d1c85d19d181979aa5f5dae4ca039c7571b0472f8e5b` | `35f6b03a91bd37c0d134d1c85d19d181979aa5f5dae4ca039c7571b0472f8e5b` | 一致 |
| 35 | `apps/mobile-android/app/src/test/java/com/wxlike/mobile/ui/v2/pages/ChatsPageStateTest.kt` | wxlike-audit 未跟踪文件（untracked） | 6682 | `24b20bbd3716f0b70eb5e5cebb665735f55bf7f2421a686e26cca4bf40b2d98e` | `24b20bbd3716f0b70eb5e5cebb665735f55bf7f2421a686e26cca4bf40b2d98e` | 一致 |
| 36 | `apps/mobile-android/docs/ui-v2-contract-matrix.md` | wxlike-audit 未跟踪文件（untracked） | 56115 | `a8dfe603d306adb137bce9f6353c8efd406ce809255591bd8a4a88f3f6c72ded` | `a8dfe603d306adb137bce9f6353c8efd406ce809255591bd8a4a88f3f6c72ded` | 一致 |
| 37 | `apps/mobile-android/docs/ui-v2-implementation-matrix.md` | wxlike-audit 未跟踪文件（untracked） | 9997 | `7413034521ac5815b8c217dd7aa4dd4bb09a059b9e321fe9523e20b6ac851c66` | `7413034521ac5815b8c217dd7aa4dd4bb09a059b9e321fe9523e20b6ac851c66` | 一致 |
| 38 | `apps/mobile-android/docs/ui-v2-page-audit.md` | wxlike-audit 未跟踪文件（untracked） | 3517 | `4f5f1500ec3b3475ebdb074c541d70a027a1b3a85fd54cbecac86c9084620592` | `4f5f1500ec3b3475ebdb074c541d70a027a1b3a85fd54cbecac86c9084620592` | 一致 |
| 39 | `apps/mobile-android/docs/ui-v2-page-spec.md` | wxlike-audit 未跟踪文件（untracked） | 10715 | `962d318dc21dc27b8103fd8c1a52003ad5ffcf53ebc3294c5958607763b970c0` | `962d318dc21dc27b8103fd8c1a52003ad5ffcf53ebc3294c5958607763b970c0` | 一致 |
| 40 | `apps/mobile-android/docs/ui-v3-acceptance.md` | wxlike-audit 未跟踪文件（untracked） | 10184 | `0449c34fcf967b16aeec3d28f976ba1aaf2ac82b634a83e28252feaabc1bf281` | `0449c34fcf967b16aeec3d28f976ba1aaf2ac82b634a83e28252feaabc1bf281` | 一致 |
| 41 | `apps/mobile-android/docs/ui-v3-components.md` | wxlike-audit 未跟踪文件（untracked） | 24496 | `131e2eed783e0687aff1e90612cd7e05763133e0525fdab6fc11786824c010b9` | `131e2eed783e0687aff1e90612cd7e05763133e0525fdab6fc11786824c010b9` | 一致 |
| 42 | `apps/mobile-android/docs/ui-v3-icon-inventory.md` | wxlike-audit 未跟踪文件（untracked） | 124671 | `8cd898fa582c2cebe8faab0051ae6f821b5b77d230d47ec09d2b3a492b878a0b` | `8cd898fa582c2cebe8faab0051ae6f821b5b77d230d47ec09d2b3a492b878a0b` | 一致 |
| 43 | `apps/mobile-android/docs/ui-v3-page-audit.md` | wxlike-audit 未跟踪文件（untracked） | 6429 | `26c77768c0bf22b2114348a88b006c346e25abc3ccbb23c84e2580e91a2ef27b` | `26c77768c0bf22b2114348a88b006c346e25abc3ccbb23c84e2580e91a2ef27b` | 一致 |
| 44 | `apps/mobile-android/docs/ui-v3-spec.md` | wxlike-audit 未跟踪文件（untracked） | 22739 | `27e68c3dd67118806d80a00447727d6d6c5e27e7812eaaa1a075847fefe0b30e` | `27e68c3dd67118806d80a00447727d6d6c5e27e7812eaaa1a075847fefe0b30e` | 一致 |
| 45 | `apps/mobile-android/docs/ui-v4-acceptance.md` | wxlike-audit 未跟踪文件（untracked） | 26262 | `79aa521e013ce94c1e2352b84966c2801245c73565ec49a044aaf687ff416bc5` | `79aa521e013ce94c1e2352b84966c2801245c73565ec49a044aaf687ff416bc5` | 一致 |
| 46 | `apps/mobile-android/docs/ui-v4-spec.md` | wxlike-audit 未跟踪文件（untracked） | 6042 | `648b3931db45d179844ffa8cef21f478fff1849a1dae92ae61332ae2a9b3c057` | `648b3931db45d179844ffa8cef21f478fff1849a1dae92ae61332ae2a9b3c057` | 一致 |

**校验结论**：46/46 个文件目标与源逐字节一致，平移未夹带任何修改。

## 2. 编译与单测验证

- 构建命令：`JAVA_HOME=/home/user/toolchains/jdk17 ANDROID_HOME=/home/user/toolchains/android-sdk ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk PATH=$JAVA_HOME/bin:/home/user/toolchains/gradle-8.11.1/bin:$PATH gradle assembleDebug testDebugUnitTest --no-daemon --offline（单测复跑追加 --no-build-cache 强制本地执行）`
- 离线模式：offline。首次离线构建在 :app:checkFfiBindings 因干净工作树缺少 gitignored 的 UniFFI 绑定而失败（非缺依赖）；补全 crates/ffi/generated/kotlin 后离线构建成功，未触发 --offline 缺缓存，故未使用在线重试。
- `assembleDebug`：PASS：BUILD SUCCESSFUL，:app:assembleDebug 产出 app-debug.apk
- `testDebugUnitTest`：PASS：:app:testDebugUnitTest 通过，ChatsPageStateTest tests=8 / failures=0 / errors=0 / skipped=0（先 FROM-CACHE，后以 --no-build-cache 强制本地重跑，XML timestamp 2026-12-11T07:12:53Z）；`ChatsPageStateTest` 用例数：**8**
- 测试报告：`apps/mobile-android/app/build/reports/tests/testDebugUnitTest/index.html（XML：apps/mobile-android/app/build/test-results/testDebugUnitTest/TEST-com.wxlike.mobile.ui.v2.pages.ChatsPageStateTest.xml）`
- APK 路径：`apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk`
- APK 大小：18001109 bytes
- APK sha256：`12593cbbc1aa2a3db7258ee896eec381af491fc99e08aedf674df1ec4731842d`
- 备注：APK 不含 jniLibs 原生 .so（assembleDebug 不要求，详见 §4）；APK sha256 为最终产物实测值。测试 8 例：retry_afterFailure_restartsLoadingThenRefetches、realRepo_emptyList_showsEmpty_andNeverFallsBackToDemo、realRepo_failure_showsFailedWithRealMessage、repoNull_returnsDemo_andIgnoresAnyError、realRepo_success_nonEmpty_isReadyWithItems、realRepo_failure_nonBlankThrowableMessage_isPreserved、realRepo_initialLoad_afterTabRecreate_isLoading_notBlankOrDemo、realRepo_failure_blankThrowableMessage_usesToString。

## 3. 必要修正清单（仅为编译/单测通过的最小修改）

**导入源码层面零修正。** 复制后的全部 46 个导入文件未做任何内容修改（源/目标 sha256 全部一致，见 §1）。首次离线构建失败仅因干净工作树缺少 gitignored 的 UniFFI 生成绑定（属本地构建前置补全，非导入文件修改，详见 §2、§4）；补全后 `assembleDebug` 与 `testDebugUnitTest` 均通过。若后续为编译通过对导入文件做过最小修改，将在本表追加登记文件、行号与原因。

## 4. 按边界未迁移 / 未入库项

- `apps/mobile-android/.kotlin/`：Kotlin 构建缓存垃圾，**不入库**（源树与目标树均不复制；构建若在目标树重新生成，提交前删除/不 stage）。
- `build/`、`.gradle/`、`app/build/`、`local.properties`、`*.iml`：构建产物/本地配置，由模块 `.gitignore` 覆盖，不入库。
- `scripts/ui/`（离屏截图链路：`audit-pages-ui.sh`、`audit-v3.sh`、`build-apk.sh`、`compile-check.sh`、`icon-fit-check.py`、`measure_v4.py`、`README.md`）：按任务边界本次**只读评估、暂不迁移**，留待后续 PR。
- 旧 UI 树 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/`（`AppNav.kt`、`chat/`、`components/`、`conversations/`、`login/`、`theme/`）：**完整保留、未删除**；`MainActivity` 入口已切到 `ui.v2.WxV2Root`，旧树文件仍参与编译，后续 PR 再决定退役。
- `crates/` 受版本控制源码：本次零改动，未触碰。
- `crates/ffi/generated/kotlin/`（UniFFI 生成 Kotlin 绑定，根 `.gitignore` 第 25 行 `crates/ffi/generated/` 覆盖）：干净工作树首次 `assembleDebug` 被 `:app:checkFfiBindings` 拦截（缺绑定目录）。已从只读源树 `wxlike-audit` 复制 `crates/ffi/generated/kotlin/` 到目标（仅 `uniffi/wxlike_ffi/wxlike_ffi.kt` 一个文件，sha256 `e38bd3376684e292b7ce8daec67e9110a9e0c32697ca47dd2bbe356f958a8374`，源/目标一致），仅作本地编译前置；该目录 gitignored、**不入库**，未修改 `crates/` 任何受版本控制文件。
- `app/src/main/jniLibs/**/*.so`（arm64-v8a / armeabi-v7a / x86_64 三个 ABI）：本次未复制。`assembleDebug` 不要求原生 `.so` 即可打包（产出 APK 18,001,109 bytes；源树含 `.so` 的历史 APK 约 35.7 MB）。运行时 FFI 加载需另行 `cargo-ndk` / `scripts/build-rust.sh` 构建，属后续 PR 范围。
- 未执行 `git push`；提交仅在本地分支 `p2/android-v2`。

## 5. 提交信息

- commit message：`feat(android): Android v2 全量平移入库（ADR-007）`
- commit sha 与 diffstat：提交完成后由 `git rev-parse HEAD` 与 `git show --stat HEAD` 取得，在交付说明中回报；本清单不记录自身提交 sha，以避免自引用失效。
