//! The user-agent stylesheet (after the HTML spec's "Rendering" section).

pub const UA_CSS: &str = r#"
html, address, blockquote, body, center, dialog, div, figure, figcaption, footer, form, header, hr, legend, listing, main, p,
plaintext, pre, search, xmp, article, aside, h1, h2, h3, h4, h5, h6, hgroup, nav, section, dir, dd, dl, dt, menu, ol, ul,
details, summary, fieldset, optgroup, frameset, frame { display: block; }
head, link, meta, script, style, title, template, noscript, datalist, param, base, basefont, area, map, noembed, noframes,
rp, [hidden]:not([hidden=until-found]), dialog:not([open]), audio:not([controls]), object, embed,
source, track, slot, colgroup > col { display: none; }
li { display: list-item; }
table { display: table; border-spacing: 2px; border-collapse: separate; box-sizing: border-box; }
caption { display: table-caption; text-align: center; }
colgroup { display: table-column-group; }
col { display: table-column; }
thead { display: table-header-group; vertical-align: middle; }
tbody { display: table-row-group; vertical-align: middle; }
tfoot { display: table-footer-group; vertical-align: middle; }
tr { display: table-row; vertical-align: inherit; }
td, th { display: table-cell; vertical-align: inherit; padding: 1px; }
th { font-weight: bold; text-align: -webkit-center; }
ruby { display: ruby; } rt { display: none; }
body { margin: 8px; }
p, blockquote, figure, dl, xmp, plaintext, pre, listing { margin-top: 1em; margin-bottom: 1em; }
blockquote, figure { margin-left: 40px; margin-right: 40px; }
dd { margin-left: 40px; }
h1 { font-size: 2em; margin-top: 0.67em; margin-bottom: 0.67em; font-weight: bold; }
h2 { font-size: 1.5em; margin-top: 0.83em; margin-bottom: 0.83em; font-weight: bold; }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em; font-weight: bold; }
h4 { font-size: 1em; margin-top: 1.33em; margin-bottom: 1.33em; font-weight: bold; }
h5 { font-size: 0.83em; margin-top: 1.67em; margin-bottom: 1.67em; font-weight: bold; }
h6 { font-size: 0.67em; margin-top: 2.33em; margin-bottom: 2.33em; font-weight: bold; }
article h1, aside h1, nav h1, section h1 { font-size: 1.5em; margin-top: 0.83em; margin-bottom: 0.83em; }
dir, menu, ol, ul { margin-top: 1em; margin-bottom: 1em; padding-left: 40px; }
ol { list-style-type: decimal; }
ul { list-style-type: disc; }
ul ul, ol ul, menu ul, dir ul { list-style-type: circle; }
ul ul ul, ol ul ul, ul ol ul, ol ol ul { list-style-type: square; }
ol ol, ol ul, ul ol, ul ul, menu ol, menu ul { margin-top: 0; margin-bottom: 0; }
input[type=hidden] { display: none !important; }
hr { color: gray; border-style: inset; border-width: 1px; margin: 0.5em auto; overflow: hidden; }
fieldset { margin-left: 2px; margin-right: 2px; border: 2px groove ThreeDFace; padding: 0.35em 0.75em 0.625em; }
legend { padding-left: 2px; padding-right: 2px; }
b, strong { font-weight: bolder; }
i, cite, em, var, dfn, address { font-style: italic; }
code, kbd, samp, tt, pre, listing, plaintext, xmp { font-family: monospace; }
pre, listing, plaintext, xmp { white-space: pre; }
small { font-size: smaller; }
big { font-size: larger; }
sub { vertical-align: sub; font-size: smaller; }
sup { vertical-align: super; font-size: smaller; }
u, ins { text-decoration: underline; }
s, strike, del { text-decoration: line-through; }
mark { background-color: yellow; color: black; }
abbr[title] { text-decoration: underline; }
a:any-link { color: #0000EE; text-decoration: underline; cursor: pointer; }
center { text-align: center; }
nobr { white-space: nowrap; }
q::before { content: open-quote; }
q::after { content: close-quote; }
img, video, canvas, svg, picture, input, select, textarea, button, iframe { display: inline-block; }
picture { display: inline; }
svg:not(:root) { overflow: hidden; }
input, select, button, textarea { font: 13.333px Arial; color: black; letter-spacing: normal; word-spacing: normal; text-transform: none; text-indent: 0; text-shadow: none; text-align: start; }
input { background-color: white; border: 2px inset #767676; padding: 1px 2px; }
textarea { background-color: white; border: 1px solid #767676; padding: 2px; font-family: monospace; white-space: pre-wrap; overflow-wrap: break-word; }
input[type=search], input[type=checkbox], input[type=radio], input[type=submit], input[type=button], input[type=reset], input[type=color], button, select, progress, meter { box-sizing: border-box; }
input[type=checkbox], input[type=radio] { margin: 3px 3px 3px 4px; padding: 0; border: none; background-color: transparent; }
input[type=radio] { margin: 3px 3px 0 5px; }
input[type=submit], input[type=button], input[type=reset], button { padding: 1px 6px; border: 2px outset #767676; background-color: #efefef; text-align: center; }
input[type=image] { border: none; padding: 0; background-color: transparent; }
input[type=range] { margin: 2px; padding: 0; border: none; background-color: transparent; }
input[type=color] { width: 50px; height: 27px; border: 1px solid #767676; padding: 1px 2px; background-color: #efefef; }
input[type=file] { border: none; padding: 0; background-color: transparent; }
select { border: 1px solid #767676; padding: 0; background-color: white; }
button:disabled, input[type=submit]:disabled, input[type=button]:disabled, input[type=reset]:disabled, input[type=color]:disabled, select:disabled { color: rgba(16, 16, 16, 0.3); background-color: rgba(239, 239, 239, 0.3); border-color: rgba(118, 118, 118, 0.3); }
input:disabled, textarea:disabled { color: rgb(84, 84, 84); background-color: rgba(239, 239, 239, 0.3); border-color: rgba(118, 118, 118, 0.3); }
select[multiple], select[size] { display: inline-block; }
option, optgroup { display: block; }
select > option, select > optgroup { display: none; }
button { display: inline-block; }
details > summary:first-of-type { display: list-item; list-style: disclosure-closed inside; }
details[open] > summary:first-of-type { list-style-type: disclosure-open; }
details:not([open]) > :not(summary:first-of-type) { display: none; }
dialog[open] { position: absolute; left: 0; right: 0; margin: auto; border: solid; padding: 1em; background: white; color: black; }
marquee { display: inline-block; }
meter, progress { display: inline-block; width: 10em; height: 1em; vertical-align: -0.2em; }
meter { width: 5em; }
table { text-indent: initial; }
td[nowrap], th[nowrap] { white-space: nowrap; }
figcaption { display: block; }
"#;
