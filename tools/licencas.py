#!/usr/bin/env python3
"""Junta as licenças das bibliotecas que vão dentro do programa.

Lê a saída de `cargo metadata --format-version 1` na entrada padrão e
escreve na saída o nome, a versão e a licença de cada biblioteca, seguidos
dos textos de licença e avisos que ela traz (LICENSE*, COPYING*, NOTICE*).
Usado por tools/release.sh para o arquivo LICENCAS-DE-TERCEIROS.txt.
"""
import json
import os
import sys

PREFIXES = ("license", "licence", "copying", "notice", "unlicense")


def main():
    meta = json.load(sys.stdin)
    root = (meta.get("resolve") or {}).get("root")
    used = {n["id"] for n in (meta.get("resolve") or {}).get("nodes", [])}
    pkgs = [p for p in meta["packages"] if p["id"] in used and p["id"] != root]
    pkgs.sort(key=lambda p: (p["name"], p["version"]))
    out = sys.stdout
    out.write("Bibliotecas de terceiros usadas pelo OpenStitch\n")
    out.write("Third-party libraries used by OpenStitch\n")
    out.write("=" * 72 + "\n\n")
    for p in pkgs:
        out.write(f"{p['name']} {p['version']}: {p.get('license') or '(licença não declarada)'}\n")
        if p.get("repository"):
            out.write(f"  {p['repository']}\n")
    out.write("\n")
    for p in pkgs:
        folder = os.path.dirname(p["manifest_path"])
        files = sorted(f for f in os.listdir(folder) if f.lower().startswith(PREFIXES) and os.path.isfile(os.path.join(folder, f)))
        out.write("=" * 72 + "\n")
        out.write(f"{p['name']} {p['version']} ({p.get('license') or '?'})\n")
        out.write("=" * 72 + "\n")
        if not files:
            out.write(f"O pacote não traz o texto da licença; vale o texto padrão de {p.get('license') or 'sua licença'}.\n\n")
            continue
        for f in files:
            with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as fh:
                out.write(f"--- {f} ---\n")
                out.write(fh.read().rstrip() + "\n\n")


if __name__ == "__main__":
    main()
