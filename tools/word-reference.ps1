# Regenerates assets/word-reference.docx:  pwsh tools/word-reference.ps1
#
# The styles Word documents are exported with: Pandoc's own reference document, with the look of a
# SharePoint page (the sizes and colors in web/editor.css; a pixel is 3/4 of a point). Needs Pandoc.
# The result can also be changed by hand in Word: change its styles, not its text.
param([string]$Out = "$PSScriptRoot/../assets/word-reference.docx")
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

# Pandoc writes the document to standard output; PowerShell would change its bytes.
$start = [System.Diagnostics.ProcessStartInfo]::new('pandoc', '--print-default-data-file reference.docx')
$start.RedirectStandardOutput = $true
$start.UseShellExecute = $false
$process = [System.Diagnostics.Process]::Start($start)
$package = [System.IO.MemoryStream]::new()
$process.StandardOutput.BaseStream.CopyTo($package)
$process.WaitForExit()
if ($process.ExitCode -ne 0) { throw "pandoc failed: $($process.ExitCode)" }

$w = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
$zip = [System.IO.Compression.ZipArchive]::new($package, 'Update', $true)
$entry = $zip.GetEntry('word/styles.xml')
$styles = [xml]::new()
$stream = $entry.Open(); $styles.Load($stream); $stream.Dispose()
$ns = [System.Xml.XmlNamespaceManager]::new($styles.NameTable)
$ns.AddNamespace('w', $w)

function Read-Xml([string]$xml) {
  $part = $styles.CreateDocumentFragment()
  $part.InnerXml = $xml -replace '^<(w:\w+)', "<`$1 xmlns:w=`"$w`""
  return , $part
}

# Gives a style new paragraph and run properties, and shows it in Word's list of styles.
function Set-Style([string]$id, [string]$paragraph, [string]$run) {
  $style = $styles.SelectSingleNode("//w:style[@w:styleId='$id']", $ns)
  if (-not $style) { throw "no style $id" }
  foreach ($name in 'pPr', 'rPr', 'semiHidden', 'unhideWhenUsed') {
    $style.SelectNodes("w:$name", $ns) | ForEach-Object { [void]$style.RemoveChild($_) }
  }
  if ($paragraph) { [void]$style.AppendChild((Read-Xml "<w:pPr>$paragraph</w:pPr>")) }
  if ($run) { [void]$style.AppendChild((Read-Xml "<w:rPr>$run</w:rPr>")) }
}

# The colors in web/editor.css. Lengths are in twentieths of a point, 15 to a pixel. Word, like the
# page, has the larger of two paragraphs' spaces between them, not both.
$text = '323130'; $headingRule = 'EDEBE9'; $rule = 'C8C6C4'; $card = 'F6F8FA'; $border = 'D8DEE4'
$code = 'F3F2F1'; $link = '0078D4'; $quote = '605E5C'
$body = '<w:rFonts w:ascii="Segoe UI" w:hAnsi="Segoe UI" w:eastAsia="Segoe UI" w:cs="Segoe UI" />'
$semibold = '<w:rFonts w:ascii="Segoe UI Semibold" w:hAnsi="Segoe UI Semibold" w:eastAsia="Segoe UI" w:cs="Segoe UI Semibold" />'
$mono = '<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas" />'

# Normal text: 14px, in lines of 21px (1.13 times Segoe UI's own).
$defaults = $styles.SelectSingleNode('//w:docDefaults', $ns)
$defaults.SelectSingleNode('w:rPrDefault/w:rPr', $ns).InnerXml = (Read-Xml "<w:rPr>$body<w:color w:val=`"$text`" /><w:sz w:val=`"21`" /><w:szCs w:val=`"21`" /><w:lang w:val=`"en-US`" w:eastAsia=`"zh-CN`" w:bidi=`"ar-SA`" /></w:rPr>").FirstChild.InnerXml
$defaults.SelectSingleNode('w:pPrDefault/w:pPr', $ns).InnerXml = (Read-Xml '<w:pPr><w:spacing w:after="126" w:line="271" w:lineRule="auto" /></w:pPr>').FirstChild.InnerXml
Set-Style BodyText '<w:spacing w:before="0" w:after="126" />' ''
# After a heading, a list, a table and so on.
Set-Style FirstParagraph '<w:spacing w:before="126" w:after="126" />' ''
Set-Style Compact '<w:spacing w:before="0" w:after="0" />' ''

# Headings: 28, 24, 20 and 18px; 5 and 6 at body size. A rule under the first two.
$sizes = 42, 36, 30, 27, 21, 21
foreach ($level in 1..6) {
  $size = $sizes[$level - 1]
  $under = if ($level -le 2) { "<w:pBdr><w:bottom w:val=`"single`" w:sz=`"6`" w:space=`"4`" w:color=`"$headingRule`" /></w:pBdr>" } else { '' }
  $run = "$semibold<w:color w:val=`"$text`" /><w:sz w:val=`"$size`" /><w:szCs w:val=`"$size`" />"
  Set-Style "Heading$level" "<w:keepNext /><w:keepLines />$under<w:spacing w:before=`"$($size * 10)`" w:after=`"$($size * 4)`" w:line=`"235`" w:lineRule=`"auto`" /><w:outlineLvl w:val=`"$($level - 1)`" />" $run
  Set-Style "Heading${level}Char" '' $run
}
$titleRun = "$semibold<w:color w:val=`"$text`" /><w:sz w:val=`"48`" /><w:szCs w:val=`"48`" />"
Set-Style Title '<w:spacing w:after="160" w:line="264" w:lineRule="auto" />' $titleRun
Set-Style TitleChar '' $titleRun

# Quotes, code and links.
Set-Style BlockText "<w:pBdr><w:left w:val=`"single`" w:sz=`"18`" w:space=`"10`" w:color=`"$rule`" /></w:pBdr><w:spacing w:before=`"126`" w:after=`"126`" /><w:ind w:left=`"255`" />" "<w:color w:val=`"$quote`" />"
Set-Style VerbatimChar '' "$mono<w:sz w:val=`"19`" /><w:shd w:val=`"clear`" w:color=`"auto`" w:fill=`"$code`" />"
Set-Style Hyperlink '' "<w:color w:val=`"$link`" /><w:u w:val=`"single`" />"
[void]$styles.DocumentElement.AppendChild((Read-Xml ("<w:style w:type=`"paragraph`" w:customStyle=`"1`" w:styleId=`"SourceCode`"><w:name w:val=`"Source Code`" /><w:basedOn w:val=`"Normal`" /><w:link w:val=`"VerbatimChar`" /><w:qFormat />" +
  "<w:pPr><w:pBdr>" + (-join ('top', 'left', 'bottom', 'right' | ForEach-Object { "<w:$_ w:val=`"single`" w:sz=`"6`" w:space=`"6`" w:color=`"$border`" />" })) +
  "</w:pBdr><w:shd w:val=`"clear`" w:color=`"auto`" w:fill=`"$code`" /><w:wordWrap w:val=`"0`" /><w:spacing w:before=`"120`" w:after=`"200`" w:line=`"264`" w:lineRule=`"auto`" /><w:ind w:left=`"140`" w:right=`"140`" /></w:pPr><w:rPr>$mono<w:sz w:val=`"19`" /></w:rPr></w:style>")))

# A divider is a paragraph with a line below it, and no height of its own.
[void]$styles.DocumentElement.AppendChild((Read-Xml ("<w:style w:type=`"paragraph`" w:customStyle=`"1`" w:styleId=`"Divider`"><w:name w:val=`"Divider`" /><w:basedOn w:val=`"Normal`" /><w:next w:val=`"BodyText`" /><w:qFormat />" +
  "<w:pPr><w:pBdr><w:bottom w:val=`"single`" w:sz=`"6`" w:space=`"0`" w:color=`"$rule`" /></w:pBdr><w:spacing w:before=`"262`" w:after=`"322`" w:line=`"20`" w:lineRule=`"exact`" /></w:pPr><w:rPr><w:sz w:val=`"2`" /><w:szCs w:val=`"2`" /></w:rPr></w:style>")))

# Tables: a grid, with a shaded header row.
$table = $styles.SelectSingleNode("//w:style[@w:styleId='Table']", $ns)
foreach ($name in 'tblPr', 'tblStylePr') {
  $table.SelectNodes("w:$name", $ns) | ForEach-Object { [void]$table.RemoveChild($_) }
}
$grid = -join ('top', 'left', 'bottom', 'right', 'insideH', 'insideV' | ForEach-Object { "<w:$_ w:val=`"single`" w:sz=`"6`" w:space=`"0`" w:color=`"$border`" />" })
$margins = '<w:top w:w="90" w:type="dxa" /><w:left w:w="150" w:type="dxa" /><w:bottom w:w="90" w:type="dxa" /><w:right w:w="150" w:type="dxa" />'
[void]$table.AppendChild((Read-Xml "<w:tblPr><w:tblInd w:w=`"0`" w:type=`"dxa`" /><w:tblBorders>$grid</w:tblBorders><w:tblCellMar>$margins</w:tblCellMar></w:tblPr>"))
[void]$table.AppendChild((Read-Xml "<w:tblStylePr w:type=`"firstRow`"><w:rPr>$semibold</w:rPr><w:tcPr><w:shd w:val=`"clear`" w:color=`"auto`" w:fill=`"$card`" /></w:tcPr></w:tblStylePr>"))

$entry.Delete()
$stream = $zip.CreateEntry('word/styles.xml').Open()
$styles.Save($stream)
$stream.Dispose()
# Word's current mode (15, for Word 2013 and later) and what Word sets with it. Without these, Word
# opens a document in compatibility mode. Pandoc passes them on.
$entry = $zip.GetEntry('word/settings.xml')
$settings = [xml]::new()
$stream = $entry.Open(); $settings.Load($stream); $stream.Dispose()
$modes = [ordered]@{
  compatibilityMode = 15; overrideTableStyleFontSizeAndJustification = 1; enableOpenTypeFeatures = 1
  doNotFlipMirrorIndents = 1; differentiateMultirowTableHeaders = 1; useWord2013TrackBottomHyphenation = 0
}
$compat = $settings.CreateElement('w', 'compat', $w)
foreach ($name in $modes.Keys) {
  $setting = $settings.CreateElement('w', 'compatSetting', $w)
  [void]$setting.SetAttribute('name', $w, $name)
  [void]$setting.SetAttribute('uri', $w, 'http://schemas.microsoft.com/office/word')
  [void]$setting.SetAttribute('val', $w, [string]$modes[$name])
  [void]$compat.AppendChild($setting)
}
$after = $settings.SelectSingleNode('//w:rsids', $ns)
if (-not $after) { throw 'no place for the compatibility settings' }
[void]$after.ParentNode.InsertBefore($compat, $after)
$entry.Delete()
$stream = $zip.CreateEntry('word/settings.xml').Open()
$settings.Save($stream)
$stream.Dispose()

# Letter paper with the page's margins: 48px above and below, 64px at the sides. Without these, Word
# has its own: 1 inch (96px).
$entry = $zip.GetEntry('word/document.xml')
$document = [xml]::new()
$stream = $entry.Open(); $document.Load($stream); $stream.Dispose()
$section = $document.SelectSingleNode('//w:body/w:sectPr', $ns)
if (-not $section) { throw 'no section to set the margins of' }
$page = $document.CreateDocumentFragment()
$page.InnerXml = "<w:pgSz xmlns:w=`"$w`" w:w=`"12240`" w:h=`"15840`" />" +
  "<w:pgMar xmlns:w=`"$w`" w:top=`"720`" w:right=`"960`" w:bottom=`"720`" w:left=`"960`" w:header=`"360`" w:footer=`"360`" w:gutter=`"0`" />"
[void]$section.AppendChild($page)
$entry.Delete()
$stream = $zip.CreateEntry('word/document.xml').Open()
$document.Save($stream)
$stream.Dispose()

$zip.Dispose()
[System.IO.File]::WriteAllBytes([System.IO.Path]::GetFullPath($Out), $package.ToArray())
"wrote $Out ($($package.Length) bytes)"
