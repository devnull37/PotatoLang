#!/usr/bin/env python3
"""Generate the self-contained E5 results browser from the report's measured data."""
import argparse
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
PAGE = r'''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Yukon E5 results</title>
<style>
*{box-sizing:border-box}body{margin:0;background:transparent;color:var(--foreground,#222);font:14px/1.5 var(--font-sans,system-ui)}
h1{font-size:22px;margin:0 0 4px}h2{font-size:16px;margin:24px 0 10px}p{margin:8px 0}small,.muted{color:var(--muted-foreground,#666)}
label{display:flex;gap:12px;align-items:center;margin:18px 0 12px}select{font:inherit;color:inherit;background:var(--background,white);border:1px solid var(--border,#ccc);border-radius:6px;padding:7px 10px;max-width:75%}
.model{padding:12px 0;border-top:1px solid var(--border,#ddd)}.model-head{display:flex;justify-content:space-between;gap:12px;flex-wrap:wrap}.track{height:8px;background:var(--muted,#ddd);border-radius:4px;overflow:hidden;margin-top:8px}.fill{height:100%;background:var(--chart-1,#2776bd)}
.stats{display:flex;gap:16px;flex-wrap:wrap;margin-top:6px;font-size:13px}.partial{color:var(--muted-foreground,#666)}
.scroll{overflow:auto}table{border-collapse:collapse;width:100%;font-size:13px}th,td{text-align:left;padding:9px 7px 9px 0;border-bottom:1px solid var(--border,#ddd);vertical-align:top}th{font-weight:600;color:var(--muted-foreground,#666)}
.fail{color:var(--destructive,#a52a2a)}.pass{color:var(--success,#247840)}ul{padding-left:20px}li{margin:7px 0}.hash{overflow-wrap:anywhere;font:11px var(--font-mono,monospace)}
</style><body>
<h1>Yukon E5 · frozen pre-P5 evaluation</h1>
<p class="muted" id="coverage"></p>
<label for="arm">Condition <select id="arm"></select></label>
<p id="mode" class="muted"></p><div id="models"></div>
<h2>Paired comparison with Python</h2><div class="scroll"><table><thead><tr><th>Model</th><th>First gap · 95% CI</th><th>Final gap · 95% CI</th><th>Total / first-output tokens</th></tr></thead><tbody id="comparisons"></tbody></table></div>
<p class="muted">Intervals use 10,000 paired task-cluster bootstrap draws. Partial results are provisional. Differences under 10 points are treated as inconclusive. Native first-output usage is unavailable.</p>
<h2>Leading first-draft failures · S1</h2><ul id="causes"></ul>
<h2>Release gates</h2><div class="scroll"><table><thead><tr><th>Gate</th><th>Verdict</th><th>Evidence / limitation</th></tr></thead><tbody id="gates"></tbody></table></div>
<h2>Open issues</h2><ul>
<li>P5/M6 performance is TODO; the Markdown report supplies exact build, timing, parity and fuzz commands.</li>
<li>DeepSeek, Kimi and GLM Go endpoints are blocked by weekly quota. MiMo and the smaller Nemotron model provide fallback measurements; incomplete coverage is explicit.</li>
<li>The indent-only frontend is unavailable. Opus and Haiku remain unmeasured; GPT-6.1-Sol replaces Luna as requested.</li>
<li id="audit"></li></ul>
<p class="muted">The first-time / 20× Python product claim is not established by these measurements.</p>
<p class="hash" id="hash"></p>
<script>
const data=__DATA__,meta=__META__;
const names=['sonnet-5.5','gpt-6.1-sol','mimo-v2.6-flash-free','nemotron-3.5-lightning-free'];
const arms=['S4','S1','S5-0.8k','S5-1.5k','S5-2.5k','F0','F1','F2','DG-concise','DG-detailed','ED-text','ED-ptl','P','P-full','L-checked'];
const labels={'S4':'S4 · emitted core + Not Python table','S1':'S1 · table removed','S5-0.8k':'S5 · 800-token budget','S5-1.5k':'S5 · 1,500-token budget','S5-2.5k':'S5 · 2,500-token budget','F0':'F0 · diagnostics only','F1':'F1 · hints','F2':'F2 · hints, fixes and potato fix','DG-concise':'Diagnostics · concise','DG-detailed':'Diagnostics · detailed','ED-text':'Native agent · text edits','ED-ptl':'Native agent · ptl_edit','P':'Python · check loop','P-full':'Python · native agent','L-checked':'Checked indentation'};
const $=id=>document.getElementById(id),pct=x=>x==null?'unavailable':(100*x).toFixed(1)+'%',ratio=x=>x==null?'unavailable':x.toFixed(2)+'×';
const signed=x=>(x>=0?'+':'')+(100*x).toFixed(1),ci=x=>x?signed(x.difference)+' pp ['+signed(x.lo)+', '+signed(x.hi)+'] · '+x.pairs+' pairs':'unavailable';
function node(tag,text,cls){const e=document.createElement(tag);e.textContent=text;if(cls)e.className=cls;return e}
for(const arm of arms){const o=node('option',labels[arm]);o.value=arm;$('arm').append(o)}
$('coverage').textContent=data.episodes+' closed episodes · '+data.first_drafts+' known first drafts · 30 held-out tasks × 3 samples per core condition';
$('hash').textContent='Frozen binary SHA-256: '+meta.binary_sha256;
for(const c of (data.failure_causes||[]).slice(0,5)){$('causes').append(node('li',c.code+': '+c.count+' affected first drafts. '+c.message))}
for(const [name,verdict,evidence] of data.gates){const row=document.createElement('tr');row.append(node('td',name),node('td',verdict,verdict==='PASS'?'pass':'fail'),node('td',evidence.replace(/\[CI workflow\]\([^)]*\)/,'CI workflow')));$('gates').append(row)}
const audit=data.fix_audit;
$('audit').textContent=audit.flags+' published-fix audit flags; '+audit.incomplete+' incomplete checks. Eight sampled flags were independently confirmed as parse rejections. The deterministic trap and ML audits also expose blockers.';
function draw(){
 const arm=$('arm').value,native=['ED-text','ED-ptl','P-full'].includes(arm);$('models').replaceChildren();$('comparisons').replaceChildren();
 $('mode').textContent=native?'First = first task-test run, possibly after static checks or edits. Five evaluation runs maximum.':'First = unassisted draft. Three total evaluation rounds maximum. First-draft counts retain interrupted repairs.';
 for(const model of names){
  const s=data.summary[model+'/'+arm],p=data.summary[model+'/'+(native?'P-full':'P')],box=node('div','', 'model');
  const heading=node('div','','model-head');heading.append(node('strong',model),node('small',s?(s.complete?'complete':'partial')+' · first '+s.first_drafts+'/90 · closed '+s.episodes+'/90':'unmeasured'));
  box.append(heading);
  if(s){const track=node('div','','track'),fill=node('div','','fill');fill.style.width=100*(s.first||0)+'%';track.append(fill);box.append(track);const stats=node('div','','stats');stats.append(node('span','First '+pct(s.first)),node('span','Final '+pct(s.final)),node('span','Python first '+pct(p?.first)));box.append(stats)}
  else box.append(node('p','No scored observations.','partial'));
  $('models').append(box);
  const row=document.createElement('tr');row.append(node('td',model),node('td',ci(s?.paired_first)),node('td',ci(s?.paired_final)),node('td',ratio(s?.tokens_ratio)+' / '+ratio(s?.first_output_ratio)));$('comparisons').append(row);
 }
}
$('arm').addEventListener('change',draw);draw();console.log('E5 overview: '+names.length+' models, '+arms.length+' selectable conditions; '+data.gates.length+' gates.');
</script></body></html>'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--results', type=Path, default=HERE / 'results/phaseB')
    args = parser.parse_args()
    data = json.loads((args.results / 'summary.json').read_text())
    manifest = json.loads((args.results / 'manifest.json').read_text())
    audit = data['verification'].get('fix_audit', {})
    view = {key: data[key] for key in ('summary', 'gates', 'episodes', 'first_drafts', 'failure_causes')}
    view['fix_audit'] = {'flags': len(audit.get('violations', [])),
                        'incomplete': len(audit.get('incomplete', []))}
    encode = lambda value: json.dumps(value, ensure_ascii=False).replace('<', '\\u003c')
    html = PAGE.replace('__DATA__', encode(view)).replace('__META__', encode({'binary_sha256': manifest['binary_sha256']}))
    (args.results / 'overview.html').write_text(html)


if __name__ == '__main__':
    main()
