#!/bin/sh
# Builds a release package of OpenStitch in dist/:
#   dist/openstitch-<version>-linux-<arch>/   (program, install script, docs, skills, icon)
#   dist/openstitch-<version>-linux-<arch>.tar.gz and its .sha256
# Run from the project folder:  tools/release.sh
# It stops if the tests fail or if a forbidden name shows up in the package.
set -eu

cd "$(dirname "$0")/.."
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
name="openstitch-${version}-linux-${arch}"
out="dist/${name}"

# Keep the build machine's folders (and user name) out of the program: source
# paths compiled into it are rewritten (the last matching rule wins, so the
# project folder comes after the home folder). Encoded flags allow spaces.
sep=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${HOME}=/build/home${sep}--remap-path-prefix=$(pwd)=/build/openstitch"

echo "== testes"
cargo test --release --quiet

echo "== compilando a versão otimizada"
cargo build --release --quiet

echo "== montando ${out}"
rm -rf "${out}" "${out}.tar.gz" "${out}.tar.gz.sha256"
mkdir -p "${out}/assets" "${out}/docs"
install -m 755 target/release/openstitch "${out}/openstitch"
install -m 755 tools/install.sh "${out}/install.sh"
install -m 644 assets/openstitch.svg assets/openstitch.desktop "${out}/assets/"
install -m 644 README.md "${out}/LEIA-ME.md"
install -m 644 docs/AGENTES.md "${out}/docs/AGENTES.md"
cp -R skills "${out}/skills"
install -m 644 LICENSE NOTICE "${out}/"
# the libraries inside the program ask for their notices to go along with it
cargo metadata --format-version 1 --locked --offline | python3 tools/licencas.py > "${out}/LICENCAS-DE-TERCEIROS.txt"

# Nothing from other programs or brands may ship. Words are kept split so
# this script doesn't match itself.
bad="pe""-design|pe""design|bro""ther|auto""branch|baps""stitch|edit""res|sas""td|de""compil"
if grep -rilE "${bad}" "${out}" --exclude=openstitch --exclude=LICENCAS-DE-TERCEIROS.txt; then
    echo "ERRO: os arquivos acima citam nomes que não podem ir na release." >&2
    exit 1
fi
if strings "${out}/openstitch" | grep -iqE "${bad}"; then
    echo "ERRO: o programa contém um nome que não pode ir na release." >&2
    exit 1
fi

tar -C dist -czf "${out}.tar.gz" "${name}"
(cd dist && sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256")
echo "== pronto: ${out}.tar.gz"
cat "${out}.tar.gz.sha256"
