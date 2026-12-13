{ sourceRoot }:
let id = "io.github.DarkPhilosophy.Heresia";
in ''
  install -Dm644 ${sourceRoot}/packaging/linux/${id}.desktop "$out/share/applications/${id}.desktop"
  install -Dm644 ${sourceRoot}/packaging/linux/${id}.metainfo.xml "$out/share/metainfo/${id}.metainfo.xml"
  install -Dm644 ${sourceRoot}/assets/icon/heresia-cu-fundal-dark-preview.svg "$out/share/icons/hicolor/scalable/apps/${id}.svg"
  install -Dm644 ${sourceRoot}/LICENSE "$out/share/licenses/heresia/LICENSE"
  install -Dm644 ${sourceRoot}/NOTICE "$out/share/licenses/heresia/NOTICE"
''
