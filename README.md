# sashigane（指矩）

匠の道具箱シリーズ第1弾。HTML/CSS で書いた画像テンプレートを、ブラウザなしで描き（render）、崩れを数値で検品し（check）、見本と比べる（diff）CLI。

描画エンジンは [Takumi](https://takumi.kane.tw) に任せ、sashigane は「スロット差し込み・フォント/画像の解決・検品・差分」だけを担う。独自 DSL は作らない。

## セットアップ

```bash
cargo build --release
./scripts/fetch_font.sh   # 例とテスト用の Noto Sans JP を examples/fonts/ へ
```

バイナリは `target/release/sashigane`。

## クイックスタート

```bash
# 描く
sashigane render examples/pop.html -d examples/data.json -o examples/out.png \
  --viewport 1200x630 --fonts examples/fonts

# 検品する（JSON）
sashigane check examples/pop.html -d examples/data-long.json \
  --viewport 1200x630 --fonts examples/fonts --json

# 見本と比べる
sashigane diff examples/pop.html -d examples/data.json \
  --viewport 1200x630 --fonts examples/fonts \
  --ref examples/out.png --out examples/diff.png
```

`examples/pop.html` の最小例:

```html
<div class="canvas">
  <div class="shop" data-slot="shop_name">店舗名</div>
  <div class="date" data-slot="date"></div>
</div>
```

```json
{ "shop_name": "パチンコ＆スロット サンプル新宿店", "date": "2026.12.28" }
```

## レイアウト spec（共有レイアウト）

HTML/CSS を書かずに、JSON のレイアウト定義から描画できる。各業務リポジトリはこの spec だけを生成し、HTML/CSS の知識を sashigane 側に集約する。

```bash
sashigane layout layout.json -d data.json -o out.jpg \
  --format jpeg --quality 95 --max-bytes 665600 \
  --fonts /path/to/fonts --root /path/to/assets
```

```json
{
  "viewport": [1080, 1920],
  "font_family": "Hiragino Sans W8",
  "background": "templates/dokibazu.jpg",
  "elements": [
    {"type": "text", "slot": "date", "x": 540, "y": 1468,
     "font_size": 80, "color": "#FFFFFF",
     "stroke_width": 4, "stroke_color": "#000000"},
    {"type": "box", "left": 65, "top": 1260, "width": 950, "height": 380,
     "background": "linear-gradient(#D0A900, #FFF9E6, #FFFFFF, #FFF9E6, #D0A900)",
     "border": "3px solid rgb(180,145,0)", "border_radius": 15,
     "box_shadow": "4px 4px 0 0 #000"}
  ]
}
```

- `text`: `(x, y)` は Pillow の `anchor="mm"` と同じく文字の中心。`width` 省略時はビューポート幅
- `box`: 絶対位置の矩形。`background` は CSS の色・グラデーション文字列
- `background`: `--root` 基準の画像パス
- `slot` は `-d` の JSON で埋める（`render` と同じスロット規則）

### バッチ（複数ジョブを1プロセス・並列で描画）

```bash
sashigane batch manifest.json --json
```

```json
{
  "fonts": "/path/to/fonts",
  "root": "/path/to/assets/templates",
  "format": "jpeg",
  "quality": 95,
  "max_bytes": 665600,
  "jobs": [
    {"spec": { "viewport": [1080, 1920], "elements": [] }, "data": {"slot": "値"}, "out": "out1.jpeg"},
    {"spec": { "...": "..." }, "data": {}, "out": "out2.jpeg", "root": "別のテンプレートdir"}
  ]
}
```

- フォントは1回だけ登録し、ジョブは Rayon で並列実行（フォントと、デコード済みの画像をジョブ間で共有）
- `spec` / `data` はインライン。`out` は必須。`root` / `format` / `quality` / `max_bytes` はマニフェスト既定値をジョブごとに上書き可能
- `--json` で per-job の結果（`results[].ok/bytes/error`）を返す。1件でも失敗なら exit 1（成功したジョブの出力は残る）

### 座標レイアウトを HTML テンプレートにする（`layout-to-html`）

`sashigane layout-to-html 1line.json 2lines.json 3lines.json -o template.html`

同じデザインの状態ごと（1行/2行/3行など）の layout spec を、1枚の HTML テンプレートにします。テキストの枠の数がいちばん少ない状態が基本の CSS になり、ほかの状態は `body[data-filled~="line2"]:not([data-filled~="line3"])` のような条件で上書きします。viewport・背景・フォントは全状態で同じにします。描画は変換元の layout spec と画素一致します。

`batch` のジョブは、`spec` の代わりに `template`（HTML）と `viewport: [幅, 高さ]` でも指定できます。

## スロット

- `data-slot="名前"` を付けた要素の**中身のテキスト**を data の値で置き換える
- スロット要素の中はプレーンテキストのみ（入れ子タグ不可）
- data の値は HTML エスケープしてから注入する（HTML 注入不可）
- data にキーが無ければ、テンプレート側の初期テキストを既定値に使う
- data に余ったキーは `data_unused` 警告
- data の値は文字列・数値・真偽値のみ（配列・オブジェクト・null はエラー）
- `<img data-slot-src="名前">` は値を画像のパス（`--root` 基準）として使う。値が空なら `data-empty`
- `<div data-slot-images="名前"></div>` は値 `クラス=パス,クラス=パス` を `<img class="クラス">` の並びにする（数字画像などの可変長）

### 重ね塗りと空スロット

- `data-layers="edge stroke fill"`: 値を名前の数だけ `<span data-layer="名前">` として繰り返す。`display:grid` と `grid-area:1/1` で重ね、縁取り・グラデ・影をレイヤーごとの CSS で指定する。fit は最後（一番上）のレイヤーだけを測る。
- `data-split="digits"`: 数字の並びを `<span data-run="digit">`、括弧書きを `data-run="paren"`、残りを `data-run="text"` に分ける。数字だけ大きく・別の色にできる。`digits-each` は数字を1字ずつに分けて `data-digit="0".."9"` を付ける（字ごとの余白の調整用）。`chars` は1字ずつ（縦書き用）。
- `data-format="no-weekday|month.day|weekday-en|weekday-jp"`（`data-from="キー"` で別の値から作る）と `<img data-art="dir">`（`date`・`weekday` に一致する画像を貼る）。
- 値が空のスロットには `data-empty` が付く。`<body>` には `data-filled="値のあるスロット名…"` が付くので、`body[data-filled~="shop2"] .shop` のように他のスロットの有無で配置を変えられる。

## コマンド

### `render <template.html> -d data.json -o out.png --viewport WxH`

| オプション | 既定 | 説明 |
|---|---|---|
| `-d, --data` | 必須 | JSON ファイル。`-` で標準入力 |
| `-o, --out` | 必須 | 出力パス。拡張子から形式を推定 |
| `--viewport WxH` | 必須 | キャンバスサイズ（最大 64 メガピクセル） |
| `--format` | 拡張子から | `png` / `jpeg` / `webp` |
| `--quality` | `90` | jpeg / webp の品質 |
| `--max-bytes` | なし | jpeg の最大サイズ（バイト）。超えたらサイズ比から次の品質を推定して再エンコード（下限35）。jpeg 以外ではエラー |
| `--fonts <dir>` | なし | ディレクトリ内のフォント（ttf/otf/ttc/otc/woff/woff2）を登録 |
| `--root <dir>` | テンプレのディレクトリ | 相対アセットパスの基準 |

Takumi はシステムフォントを読まないため、文字を出すには `--fonts` でフォントを渡す必要がある。画像は `--root` 基準で解決し、見つからない・デコードできない場合は exit 2。

JPEG は Takumi 内蔵エンコーダではなく `libjpeg-turbo-rs`（4:2:0・非最適化ハフマン。Pillow の品質90と同条件）で高速に書き出す。PNG / WebP は Takumi のエンコーダを使う。

### `check <template.html> -d data.json --viewport WxH [--json]`

| オプション | 既定 | 説明 |
|---|---|---|
| `--json` | off | レポートを JSON で出力 |
| `--min-font-size` | `12` | これ未満の `font-size`（px）を警告 |

v0 の検出項目:

| コード | 種別 | 内容 |
|---|---|---|
| `overflow` | error | テキストがビューポート外／自分のボックス外に出る、またはテキスト以外の要素がビューポート外 |
| `uncovered_glyph` | error | 登録フォントに無い文字（豆腐） |
| `slot_missing` | error | data にキーが無く、既定テキストも空 |
| `asset_missing` | error | 画像アセットが読めない・未対応 URL（リモート） |
| `slot_default_used` | warning | data にキーが無く、既定テキストを使用 |
| `data_unused` | warning | data にあるがテンプレートに対応するスロットが無い |
| `font_too_small` | warning | `font-size` が `--min-font-size` 未満（CSS と style 属性を正規表現で検査） |

JSON の形:

```json
{
  "ok": false,
  "template": "examples/pop.html",
  "viewport": [1200, 630],
  "metrics": { "check_ms": 62 },
  "errors": [
    { "code": "overflow", "message": "text exceeds viewport", "slot": "shop_name", "box": [60, 400, 1556, 64] }
  ],
  "warnings": [
    { "code": "slot_default_used", "message": "data value missing; template default is used", "slot": "label" }
  ]
}
```

v0 ではやらないこと: 要素同士の重なり（collision）、背景とのコントラスト、`overflow: hidden` 親によるクリップの厳密判定、複数行に跨る親ボックス基準の切り取り判定。

### `diff <template.html> -d data.json --viewport WxH --ref ref.png`

| オプション | 既定 | 説明 |
|---|---|---|
| `--ref` | 必須 | 比較対象の画像（PNG/JPEG） |
| `--out` | なし | 差分画像の出力先（差分=赤、一致=暗いグレー） |
| `--threshold` | `0.01` | 許容する差分ピクセル比率（0.0〜1.0） |
| `--json` | off | JSON 出力 |

画素のいずれかのチャンネル差が 8/255 を超えたら差分として数える。サイズ不一致は `size_mismatch` で exit 2。

## design-pop CLI について

design-pop 固有の CLI（`pop`: list / render / check / pack / preview / gallery / golden / zip）は
[../design-auto-pop-creator](../design-auto-pop-creator) の Rust crate に移した。
その `pop` バイナリはこのリポジトリをライブラリ（`sashigane`）として path 依存し、
公開しているのは汎用の描画・計測・検査 API（`engine`, `check`, `fit`, `template`, `layout`, `diff`, `batch`, `Session`, `build_session` など）。
このリポジトリは汎用 CLI（`render` / `layout` / `layout-to-html` / `batch` / `check` / `diff`）だけを持つ。

## 終了コード

| コード | 意味 |
|---|---|
| `0` | 成功（check はエラーなし、diff は threshold 以内） |
| `1` | check にエラーあり／diff が threshold 超過 |
| `2` | 引数・IO・テンプレート・アセット・サイズ不一致などの実行エラー |

## 開発

```bash
cargo test
cargo clippy --all-targets
```

- テストは `SASHIGANE_TEST_FONT`（フォントファイル）か `examples/fonts/` のフォントを使う。無い場合はテストをスキップする
- `SASHIGANE_DUMP_MEASURE=1` を付けて `check` すると、Takumi のレイアウト計測ツリーを stderr に出す（デバッグ用）

## 構成

```
src/main.rs      CLI・data 読み込み・viewport 解析・入出力
src/template.rs  data-slot の差し込みとエスケープ
src/engine.rs    Takumi の起動（フォント登録・CSS・画像解決・render/measure/uncovered）
src/check.rs     検品ロジックと JSON レポート
src/diff.rs      ピクセル差分
examples/        最小テンプレート・データ・フォント取得先
tests/cli.rs     バイナリを実行する統合テスト
```

## favorite-pop ドキバズっ取材の移植例

`examples/favorite-pop/dokibazu.html` は favorite-pop の「ドキバズっ取材」を HTML/CSS に移植したもの。テンプレート画像とフォントは favorite-pop 側の資産を参照する。

```bash
cd sashigane
cargo run -q -- render examples/favorite-pop/dokibazu.html \
  -d examples/favorite-pop/dokibazu-1line.json \
  -o /tmp/dokibazu-1.png --viewport 1080x1920 \
  --fonts ../favorite-pop/assets/fonts --root ../favorite-pop/assets

cargo run -q -- check examples/favorite-pop/dokibazu.html \
  -d examples/favorite-pop/dokibazu-1line.json --viewport 1080x1920 \
  --fonts ../favorite-pop/assets/fonts --root ../favorite-pop/assets
```

- 1行・2行・3行のデータ（`dokibazu-1line.json` / `-2line` / `-3line`）がそのまま通る（行が無い場合は空文字を渡す）
- 既存 Pillow 出力（同フォント・同座標で再現）とのピクセル差分は **0.73〜0.80%** で、差分は文字エッジのアンチエイリアスのみ。位置・サイズ・縁取りは一致する
- `--fonts` はローカルではヒラギノ（`favorite-pop/assets/fonts`）、Linux 本番では Noto Sans JP 等に差し替える。その場合 CSS の `font-family` も合わせる
- `date` / `line1` / `line2` / `line3` をスロット化。Pillow 側で行っていた日付フォーマット（`{month}月{day}日({weekday})`）は呼び出し側で文字列にして渡す

## 名前

sashigane（指矩／差し金）は大工が寸法と直角を測る L 字の定規。匠（Takumi）が使う道具シリーズの第1弾。  
将来の候補: `kizami`（切り出し）、`shitate`（仕上げ）、`kouken`（校正）、`tadasu`（自動修正）、`dogubako`（ランチャー）。

## Auto fit (`data-fit-*`)

Add these to a `data-slot` element and `render` / `check` / `diff` pick its font size (px):

| attribute | meaning |
|---|---|
| `data-fit-width` / `data-fit-height` | box the text's line box must fit (strokes and shadows are not counted) |
| `data-fit-min` | smallest size (default 10) |
| `data-fit-grow` | also enlarge, up to `data-fit-max` (default 2x the CSS size) |
| `data-fit-group` | members share one size; the height limits the sum of their lines |
| `data-fit-fill` | enlarge a unit with one visible slot until it is this wide (up to `data-fit-max`) |
| `data-fit-break` | split in two lines (needs `white-space: pre`) when that gives a larger size |
| `data-fit-*--<slot>` | override while `<slot>` has a value |

Without `data-fit-grow` the CSS size is the upper limit. `check --json` reports the solved sizes in `fit`,
a `fit_overflow` error when the minimum size does not fit, and a `fit_shrunk` warning below 70%.
Use single-line text (`white-space: nowrap`).

