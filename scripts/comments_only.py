#!/usr/bin/env python3
"""Fail if a branch changes anything but comments in .rs/.ts/.tsx/.wgsl files.

Usage: comments_only.py <repo> <base-ref> [<head-ref>]   (head defaults to the working tree)

Each changed file is read at both refs, comments are stripped with a small
tokenizer that knows strings (incl. Rust raw strings and TS template
literals), and the remaining code is compared token by token (whitespace and
trailing commas ignored). Other changed files are listed for a check by eye.
"""
import subprocess, sys, re

CODE = (".rs", ".ts", ".tsx", ".wgsl")


def strip(src: str, rust: bool) -> str:
    out, i, n = [], 0, len(src)
    while i < n:
        c = src[i]
        two = src[i:i + 2]
        if two == "//":
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if two == "/*":
            depth, i = 1, i + 2
            while i < n and depth:
                if src.startswith("/*", i) and rust:
                    depth, i = depth + 1, i + 2
                elif src.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
            out.append(" ")
            continue
        if rust and c == "r" and re.match(r'r#*"', src[i:]) and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            m = re.match(r'r(#*)"', src[i:])
            end = src.find('"' + m.group(1), i + len(m.group(0)))
            end = n if end < 0 else end + 1 + len(m.group(1))
            out.append(src[i:end]); i = end
            continue
        if c in "\"`" or (c == "'" and not rust):
            j = i + 1
            while j < n and src[j] != c:
                j += 2 if src[j] == "\\" else 1
            out.append(src[i:j + 1]); i = j + 1
            continue
        if rust and c == "'":
            # char literal ('x', '\n', '\u{..}') vs lifetime ('a)
            m = re.match(r"'(\\u\{[0-9a-fA-F]+\}|\\.|[^\\'])'", src[i:])
            if m:
                out.append(m.group(0)); i += len(m.group(0))
                continue
        out.append(c); i += 1
    return "".join(out)


def tokens(src: str, path: str):
    code = " ".join(strip(src, path.endswith((".rs", ".wgsl"))).split())
    # A trailing comma before a closing bracket never changes meaning, and formatters add or drop it.
    code = re.sub(r",\s*([}\])])", r" \1", code)
    return code.replace("(", " ( ").replace(")", " ) ").replace("{", " { ").replace("}", " } ").replace("[", " [ ").replace("]", " ] ").split()


def show(repo, ref, path):
    if ref is None:
        try:
            return open(f"{repo}/{path}", encoding="utf-8").read()
        except FileNotFoundError:
            return None
    r = subprocess.run(["git", "-C", repo, "show", f"{ref}:{path}"], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def main():
    repo, base = sys.argv[1], sys.argv[2]
    head = sys.argv[3] if len(sys.argv) > 3 else None
    diff = ["git", "-C", repo, "diff", "--name-only", base] + ([head] if head else [])
    files = [f for f in subprocess.run(diff, capture_output=True, text=True, check=True).stdout.split() if f]
    bad = 0
    for f in files:
        if not f.endswith(CODE):
            print(f"note   {f} (not code, check by eye)")
            continue
        a, b = show(repo, base, f), show(repo, head, f)
        if a is None or b is None:
            print(f"FAIL   {f} added or removed"); bad += 1; continue
        ta, tb = tokens(a, f), tokens(b, f)
        if ta == tb:
            print(f"ok     {f}")
        else:
            k = next((k for k, (x, y) in enumerate(zip(ta, tb)) if x != y), min(len(ta), len(tb)))
            print(f"FAIL   {f}: code differs near: {' '.join(ta[max(0,k-6):k+6])!r} vs {' '.join(tb[max(0,k-6):k+6])!r}")
            bad += 1
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
