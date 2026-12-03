# M-31：delivery checksum 按 Git blob 校验

## 结论

`docs/full-platform-delivery/checksums.json` 的 41 个条目已全部重新按 **committed Git blob** 的 SHA-256 生成；`contract` job 现有的 `check_contracts.py` 末尾调用 `check_delivery_checksums.py`，manifest 与仓库内容不一致即红。

## 根因

- 旧 manifest 由工作区文件哈希生成。审计基线时有 9 个文件的内容已经变化而 manifest 未更新：`00_master_guide.md`、`tasks.json`、`task_board.csv`、`teams/G17.md`、`teams/G09.md`、`teams/G14.md`、`teams/G13.md`、`teams/G02.md`、`teams/G12.md`。
- 工作区哈希在 CRLF checkout 的机器上还会把换行差异误报为内容 drift，而 CI 是 LF checkout，两边结论可能相反。

## 修复

`ci/jobs/contract/check_delivery_checksums.py`：

- `blob(repo, rev, path)` 走 `git cat-file blob <rev>:<path>`，不读工作区文件；
- `check()` 逐条比较 SHA-256，打印 manifest/实际摘要前缀，任一不符返回 1；
- `--update` 以指定 revision（默认 `HEAD`）重写 manifest，保留原有条目顺序；
- `--repo` / `--manifest` 可指向临时仓库，便于单测。

`ci/jobs/tests/test_delivery_checksums.py` 覆盖四条：

1. 干净仓库通过；
2. 只改工作区、不提交（模拟 CRLF checkout）不产生 drift；
3. 提交内容变化判 stale；
4. `--update` 后 manifest 与 blob 一致且复查通过。

CI：`contract` job 的 `check_contracts.py` 现在会调用 `check_delivery_checksums.check(...)`；该 job 已 `fetch-depth: 0`，具备完整历史。

## 证据

```
$ python3 ci/jobs/contract/check_delivery_checksums.py
41 entries match git blobs at HEAD

$ python3 -m unittest ci.jobs.tests.test_delivery_checksums -v
Ran 4 tests ... OK
```

## 残余风险

- manifest 只覆盖显式列出的 41 个交付文件，新增交付物需要人工加入 `--update`；脚本不会自动发现未列出的文件。
- 校验对象是提交内容，不是构建产物；发布包完整性仍由发布流水线自己的签名/摘要负责。
