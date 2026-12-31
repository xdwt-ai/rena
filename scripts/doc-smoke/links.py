#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""doc-smoke 链接校验（DOC-SMOKE-002）。

两类断言：
1. 仓内相对链接：README.md 与 docs/user-guide/** 全部 markdown 链接/图片引用
   指向真实存在的文件（含 #锚 点名不校验）。
2. 外链域名白名单：http(s) 链接的域名必须命中官方域清单（离线校验，不发请求）。

退出码 0=全绿；1=有断链/非法域。
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

ALLOWED_EXTERNAL_DOMAINS = {
    "www.w3.org", "w3.org", "w3c.github.io",
    "modelcontextprotocol.io",
    "www.rfc-editor.org", "rfc-editor.org", "www.ietf.org",
    "kafka.apache.org",
    "prometheus.io",
    "platform.openai.com",
    "quay.io",
    "www.rust-lang.org",
    "gitcode.com",
    "github.com",
    "img.shields.io",
    "www.xingdongweitu.com",
    "xingdongweitu.com",
    "soundstone.xingdongweitu.com",
}

LINK_RE = re.compile(r"\[[^\]]*\]\(([^)\s]+)[^)]*\)")
IMG_RE = re.compile(r"<img[^>]+src=\"([^\"]+)\"")

TARGETS = [
    "README.md",
    "README.zh-CN.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "docs/SHOWCASE.md",
    "docs/architecture/README.md",
    "docs/rfcs/README.md",
] + [
    os.path.join(dp, f)
    for dp, _, fs in os.walk(os.path.join(ROOT, "docs", "user-guide"))
    for f in fs if f.endswith(".md")
]


def check():
    failures = []
    for target in TARGETS:
        path = target if os.path.isabs(target) is False and os.path.isfile(os.path.join(ROOT, target)) else target
        full = os.path.join(ROOT, target) if not os.path.isabs(target) else target
        if not os.path.isfile(full):
            continue
        base_dir = os.path.dirname(full)
        with open(full, encoding="utf-8") as fh:
            content = fh.read()
        links = LINK_RE.findall(content) + IMG_RE.findall(content)
        for link in links:
            if link.startswith(("http://", "https://")):
                m = re.match(r"https?://([^/:?#]+)", link)
                domain = m.group(1).lower() if m else ""
                if domain not in ALLOWED_EXTERNAL_DOMAINS and not domain.endswith(".xingdongweitu.com"):
                    failures.append(f"{target}: 外链域名不在白名单: {link}")
            elif link.startswith(("#", "mailto:")):
                continue
            else:
                rel = link.split("#")[0]
                if not rel:
                    continue
                dest = os.path.normpath(os.path.join(base_dir, rel))
                # 扩展名省略形态（GitHub/vitepress 解析规则）：./quickstart → quickstart.md / quickstart/index.md
                if not os.path.exists(dest):
                    if not os.path.splitext(rel)[1] and (
                        os.path.exists(dest + ".md")
                        or os.path.exists(os.path.join(dest, "index.md"))
                    ):
                        continue
                    failures.append(f"{target}: 断链 -> {link}")
    return failures


def main():
    failures = check()
    if failures:
        print(f"LINK CHECK FAIL ({len(failures)}):")
        for f in failures:
            print("  " + f)
        sys.exit(1)
    print("LINK CHECK PASS")


if __name__ == "__main__":
    main()
