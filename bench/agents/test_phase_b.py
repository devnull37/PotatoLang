"""Protocol, intervention, feedback-bound and paired-statistics regression tests."""
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest
from unittest.mock import patch

from harness import Task, Test
from phase_b import SCRATCH, apply_edits, call, display, edit_program, episode, evaluate, merge_native_markers, native_episode, potato, specs
from adapters import Completion
from phase_b_report import edit_rejections, episodes, known_firsts, matched_ratio, native_fix_metrics, paired, set_complete
from phase_b_tools import Server
from phase_b_verify import audit_fixes


class ProtocolTests(unittest.TestCase):
    def test_v2_feedback_strips_fixes_and_hints_without_mutating_log(self):
        original={'diags':[{'code':'E107','hint':'var','fixes':[{'app':'machine'}]}],
                  'error':{'code':'R205','hint':'bounds','fixes':[{'app':'maybe'}]}}
        f0=display(original,'F0');f1=display(original,'F1')
        for node in (f0['diags'][0],f0['error']):
            self.assertNotIn('hint',node);self.assertNotIn('fixes',node)
        self.assertEqual(f1['diags'][0]['hint'],'var');self.assertNotIn('fixes',f1['diags'][0])
        self.assertIn('fixes',original['diags'][0])

    def test_test_ndjson_and_runtime_envelope(self):
        events=[{'type':'start'},{'type':'fail','failure':{'code':'R209'}},
                {'type':'summary','ok':False}]
        with patch('phase_b.call',return_value=(1,'\n'.join(map(json.dumps,events)),'')):
            got=potato(Path('/potato'),'test',Path('/main.ptl'))
        self.assertEqual(got['diags'],[{'code':'R209'}]);self.assertEqual(len(got['events']),3)
        with patch('phase_b.call',return_value=(1,json.dumps({'ok':False,'exit':1,'error':{'code':'R201'}}),'')):
            got=potato(Path('/potato'),'run',Path('/main.ptl'))
        self.assertEqual(got['diags'],[{'code':'R201'}])

    def test_protocol_failure_is_not_a_pass(self):
        with patch('phase_b.call',return_value=(0,'banner, not JSON','')):
            self.assertFalse(potato(Path('/potato'),'run',Path('/main.ptl'))['ok'])

    def test_formats_only_supported_diagnostic_endpoints(self):
        with patch('phase_b.call',return_value=(0,'{"ok":true}','')) as endpoint:
            for sub in ('outline','fix'):
                potato(Path('/potato'),sub,Path('/main.ptl'))
                self.assertNotIn('--format',endpoint.call_args.args[0])
            potato(Path('/potato'),'check',Path('/main.ptl'))
            self.assertIn('--format',endpoint.call_args.args[0])

    def test_one_shot_tool_request_stops_private_server_family(self):
        program=('import subprocess,sys,json,time; '
            'child=subprocess.Popen([sys.executable,"-c","import time; time.sleep(30)"],start_new_session=True); '
            'print(json.dumps({"type":"tool_use","part":{"tool":"read"},"child_pid":child.pid}),flush=True); '
            'time.sleep(30)')
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            rc,out,err=call([sys.executable,'-u','-c',program],Path(temp),timeout=5,reject_tools=True)
        self.assertEqual(rc,0);self.assertIn('ONE_SHOT_TOOL_REQUEST',err)
        child=json.loads(out.splitlines()[0])['child_pid']
        stat=Path(f'/proc/{child}/stat')
        if stat.exists():self.assertEqual(stat.read_text().split(') ')[1].split()[0],'Z')

    def test_feedback_bound_preserves_full_hidden_evidence(self):
        task=Task('stress',Path('/task'),'spec',{},[Test('01','x'*1100000,'wanted'*100000)])
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            with patch('phase_b.potato',side_effect=[{'ok':True,'diags':[]},
                       {'ok':True,'exit':0,'stdout':'wrong'*100000} ]):
                result=evaluate(Path('/potato'),'ptl','print(0)\n',task,Path(temp),'S1')
        self.assertEqual(len(result['tests'][0]['input']),1100000)
        self.assertLess(len(result['feedback']),3000)
        self.assertEqual(result['failure'],'wrong')


class EditTests(unittest.TestCase):
    def test_unicode_and_multiline_span(self):
        code='let café = 1\nprint(café)\n'
        self.assertEqual(apply_edits(code,[{'at':'main.ptl:1:1-4','new':'var'}]),
                         'var café = 1\nprint(café)\n')
        self.assertEqual(apply_edits(code,[{'at':'main.ptl:1:1-2:1','new':''}]),'print(café)\n')

    def test_overlaps_are_rejected(self):
        with self.assertRaises(ValueError):
            apply_edits('abcdef\n',[{'at':'f:1:1-4','new':'x'},{'at':'f:1:3-5','new':'y'}])

    def test_text_edit_is_atomic_on_nonunique_match(self):
        source='print(1)\nprint(1)\n'
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            code,result=edit_program(Path('/potato'),source,
                json.dumps({'edits':[{'old_text':'print(1)','new_text':'print(2)'}]}),'ED-text',Path(temp))
        self.assertEqual(code,source);self.assertFalse(result['ok'])

    def test_guarded_edit_calls_public_endpoint(self):
        source='print(1)\n'
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            with patch('phase_b.call',return_value=(3,json.dumps({'ok':False,'code':'A603'}),'')) as call:
                code,result=edit_program(Path('/potato'),source,'{"edits":[]}','ED-ptl',Path(temp))
                request=json.loads(call.call_args.args[2])
                self.assertEqual(request['require'],'parse');self.assertEqual(request['schema'],'ptl.edit/2')
        self.assertEqual(code,source);self.assertFalse(result['ok'])


class StatisticsTests(unittest.TestCase):
    def test_interrupted_repair_retains_failed_first_try_observation(self):
        first={'episode_key':'hard','attempt':1,'pass':False,'failure':'runtime',
               'episode_complete':False,'tokens_out':5,'tokens_estimated':False}
        error={**first,'attempt':2,'failure':'model_error','episode_complete':True}
        self.assertEqual(episodes([first,error]),[])
        observed=known_firsts([first,error])
        self.assertEqual(len(observed),1);self.assertFalse(observed[0]['first'])
        self.assertEqual(observed[0]['first_out'],5)
        self.assertEqual(known_firsts([{**error,'attempt':1}]),[])
        self.assertEqual(known_firsts([{**first,'attempt':2}]),[])

    def test_native_fix_rates_match_sources_and_deduplicate_reads(self):
        before='let x = 1\n';after='var x = 1\n';fixed=after+'print(x)\n'
        diagnostics=[{'fixes':[{'app':'machine','edits':[{'at':'main.ptl:1:1-4','new':'var'}]}]}]
        events=[{'tool':'ptl_check','source_before':before,'result':{'diags':diagnostics}},
                {'run':1,'code':before,'evaluation':{'pass':False,'diagnostics':diagnostics}},
                {'tool':'ptl_edit','source_before':before,'source_after':after,'result':{'ok':True}},
                {'tool':'ptl_fix','source_before':after,'source_after':fixed,'result':{'applied':[1]}},
                {'run':2,'code':fixed,'evaluation':{'pass':True,'diagnostics':[]}}]
        self.assertEqual(native_fix_metrics(events),(1,1,1,1))
        events[-1]['code']=fixed+'# another edit\n'
        self.assertEqual(native_fix_metrics(events),(1,1,1,0))

    def test_extra_set_coverage_requires_every_selected_model_and_arm(self):
        rows=[{'model':m,'arm':a,'task':'t','sample':s}
              for m in ('one','two') for a in ('S1','P') for s in (1,2,3)]
        self.assertTrue(set_complete(rows,['one','two'],['t']))
        self.assertFalse(set_complete(rows[:-1],['one','two'],['t']))
        self.assertFalse(set_complete(rows,['one','two','missing'],['t']))
        self.assertFalse(set_complete(rows,['one','two'],['t','missing']))
        self.assertFalse(set_complete(rows,[],['t']))

    def test_auto_fix_recheck_spends_a_round_without_a_model_call(self):
        row={'episode_key':'fix','attempt':1,'round':1,'pass':False,'failure':'compile',
             'tokens_in':10,'tokens_out':5,'tokens_estimated':False,
             'fix_round':2,'fix_evaluation':{'pass':False},'episode_complete':False}
        repair={**row,'attempt':2,'round':3,'pass':True,'failure':None,'episode_complete':True}
        del repair['fix_round'];del repair['fix_evaluation']
        result=episodes([row,repair])[0]
        self.assertFalse(result['within2']);self.assertTrue(result['within3'])
        self.assertEqual(result['rounds'],3);self.assertEqual(result['model_calls'],2)
        self.assertEqual(result['rounds_to_pass'],3)
        fixed={**row,'fix_evaluation':{'pass':True},'pass_after_fix':True,'episode_complete':True}
        result=episodes([fixed])[0]
        self.assertFalse(result['first']);self.assertTrue(result['final'])
        self.assertEqual(result['rounds_to_pass'],2)

    def test_token_ratio_uses_matched_task_clusters(self):
        a=[{'task':'a','sample':i,'tokens':2} for i in (1,2,3)]+[
            {'task':'b','sample':1,'tokens':10}, {'task':'missing','sample':1,'tokens':10000}]
        b=[{'task':'a','sample':i,'tokens':1} for i in (1,2,3)]+[
            {'task':'b','sample':1,'tokens':1}]
        self.assertEqual(matched_ratio(a,b,'tokens'),6)

    def test_rejected_edits_counts_each_tool_attempt(self):
        rows=[{'rows':[{'native_events':[
            {'tool':'ptl_edit','isError':True,'result':{'ok':False}},
            {'tool':'ptl_edit','result':{'ok':False}},
            {'tool':'ptl_edit','result':{'ok':True}},
            {'tool':'ptl_check','isError':True}]}]}]
        self.assertEqual(edit_rejections(rows),2)

    def test_task_clusters_not_independent_repeated_samples(self):
        a=[{'task':'a','sample':i,'first':True} for i in (1,2,3)]+[{'task':'b','sample':1,'first':False}]
        b=[{**r,'first':False} for r in a]
        p=paired(a,b,'first',draws=200)
        self.assertEqual(p['difference'],.5);self.assertEqual(p['tasks'],2);self.assertEqual(p['pairs'],4)

    def test_model_errors_and_incomplete_episodes_excluded(self):
        row={'episode_key':'a','attempt':1,'episode_complete':True,'failure':'model_error'}
        self.assertEqual(episodes([row]),[])
        self.assertEqual(episodes([{**row,'episode_complete':False,'failure':'wrong'}]),[])

    def test_duplicate_attempts_fail_closed(self):
        row={'episode_key':'a','attempt':1,'episode_complete':True,'failure':'wrong'}
        with self.assertRaises(ValueError): episodes([row,row])

    def test_spec_lengths_use_tokens_and_keep_whole_fences(self):
        import tiktoken
        enc=tiktoken.get_encoding('o200k_base')
        core=(Path(__file__).resolve().parents[2]/'SPEC.md').read_text()
        pages=specs(core,enc)
        self.assertNotIn('## Not Python',pages['S1']);self.assertIn('## Not Python',pages['S4'])
        for name,limit in [('S5-0.8k',800),('S5-1.5k',1500),('S5-2.5k',2500)]:
            self.assertLessEqual(len(enc.encode(pages[name])),limit)
            self.assertEqual(pages[name].count('```')%2,0)
        self.assertEqual(pages['S5-2.5k'],core)


class NativeBudgetTests(unittest.TestCase):
    def test_native_completed_pass_survives_later_cli_error(self):
        task=Task('mock',Path('/unused'),'Solve this.',{},[Test('01','','42')])
        ctx={'pages':{'S1':'language'},'binary_hash':'frozen','version':'Yukon','run_id':'test'}
        ev={'pass':True,'tests_passed':1,'tests_total':1,'failure':None,'diagnostics':[],
            'run_s':0.,'compile_ok':True,'check':{'ok':True},'tests':[],'feedback':'passed'}
        def completion(argv,wd,**kwargs):
            (wd/'main.ptl').write_text('print(42)\n')
            (wd/'tools.jsonl').write_text('\n'.join(map(json.dumps,[{'protocol':'initialize'},
                {'run':1,'code':'print(42)\n','evaluation':ev}]))+'\n')
            return 0,json.dumps({'type':'error','message':'connection lost after tool result'}),''
        with patch('phase_b.call',side_effect=completion):
            rows=native_episode(Path('/unused'),'sonnet-5.5','ED-text',task,1,ctx)
        self.assertEqual(len(rows),1);self.assertTrue(rows[0]['pass']);self.assertTrue(rows[0]['episode_complete'])
        self.assertIsNone(rows[0]['model_error']);self.assertTrue(rows[0]['native_completion_error'])

    def test_resumed_server_keeps_five_run_budget_without_call_cap(self):
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            cfg={'binary':'/unused','workdir':temp,'task':'t01_word_freq','lang':'ptl',
                 'arm':'ED-text','edit':'text','spec':'language','initial_runs':4,'initial_calls':60}
            server=Server(cfg);server.src.write_text('print(0)\n')
            self.assertEqual(server.invoke('ptl_spec',{})['runs_left'],1)
            ev={'pass':False,'tests_passed':0,'tests_total':1,'feedback':'failed'}
            with patch('phase_b_tools.evaluate',return_value=ev):
                self.assertFalse(server.invoke('ptl_run',{})['ok'])
                with self.assertRaisesRegex(ValueError,'5-run'):
                    server.invoke('ptl_run',{})
            self.assertEqual(server.runs,5);self.assertGreater(server.calls,60)

    def test_native_error_marker_preserves_evaluated_source_and_pending_edits(self):
        real={'episode_key':'ep','attempt':1,'failure':'compile','code':'original',
              'code_hash':'original hash','tokens_in':5,'tokens_out':2,'tool_calls':2,
              'tokens_estimated':False,'native_events':[],'wall_s':1,'cost_usd':None}
        marker={**real,'attempt':2,'failure':'model_error','model_error':'TIMEOUT',
                'native_marker':True,'code':'pending','resume_candidate':'pending',
                'tokens_in':3,'tokens_out':1,'tool_calls':1,'native_events':[{'tool':'ptl_edit'}]}
        merge_native_markers([real,marker],[marker])
        self.assertEqual(real['code'],'original');self.assertEqual(real['code_hash'],'original hash')
        self.assertEqual(real['resume_candidate'],'pending');self.assertEqual(real['tool_calls'],3)
        self.assertEqual((real['tokens_in'],real['tokens_out']),(8,3))

    def test_native_interruption_resumes_candidate_and_remaining_budget(self):
        task=Task('mock',Path('/unused'),'Solve this.',{},[Test('01','','42')])
        ctx={'pages':{'S1':'language'},'binary_hash':'frozen','version':'Yukon','run_id':'test'}
        original='print(0)\n';pending=original+'# pending edit\n'
        ev={'pass':False,'tests_passed':0,'tests_total':1,'failure':'compile',
            'diagnostics':[],'run_s':0.,'compile_ok':False,'check':{'ok':False},'tests':[],'feedback':'check failed'}
        def interrupted(argv,wd,**kwargs):
            (wd/'main.ptl').write_text(pending)
            events=[{'protocol':'initialize'},{'tool':'ptl_write','arguments':{'code':original}},
                    {'run':1,'code':original,'evaluation':ev},{'tool':'ptl_run'}]
            (wd/'tools.jsonl').write_text('\n'.join(map(json.dumps,events))+'\n')
            return 124,json.dumps({'type':'result','usage':{'input_tokens':5,'output_tokens':2}}),'TIMEOUT'
        with patch('phase_b.call',side_effect=interrupted):
            first=native_episode(Path('/unused'),'sonnet-5.5','ED-text',task,1,ctx)
        self.assertEqual(first[0]['failure'],'compile');self.assertFalse(first[0]['episode_complete'])
        self.assertEqual(first[1]['failure'],'model_error');self.assertTrue(first[1]['native_marker'])
        self.assertEqual(known_firsts(first)[0]['code'],original)
        merge_native_markers(first,[first[1]])
        ctx['resume']={'sonnet-5.5/ED-text/mock/1':[first[0]]}
        def resumed(argv,wd,**kwargs):
            cfg=json.loads((wd/'tools-config.json').read_text())
            self.assertEqual(cfg['initial_runs'],1);self.assertEqual(cfg['initial_calls'],2)
            self.assertEqual((wd/'main.ptl').read_text(),pending)
            self.assertIn('do not call ptl_write',argv[-1])
            passed={**ev,'pass':True,'tests_passed':1,'failure':None}
            (wd/'tools.jsonl').write_text(json.dumps({'run':2,'code':pending,'evaluation':passed})+'\n')
            return 0,json.dumps({'type':'result','usage':{'input_tokens':5,'output_tokens':2}}),''
        with patch('phase_b.call',side_effect=resumed):
            second=native_episode(Path('/unused'),'sonnet-5.5','ED-text',task,1,ctx)
        self.assertEqual(second[0]['attempt'],2);self.assertTrue(second[0]['episode_complete'])
        result=episodes([first[0]]+second)[0]
        self.assertFalse(result['first']);self.assertTrue(result['final']);self.assertEqual(result['rounds'],2)
        self.assertEqual(result['tokens'],14)

    def test_model_nonuse_is_not_excluded_as_infrastructure(self):
        task=Task('mock',Path('/unused'),'Solve this.',{},[Test('01','','42')])
        ctx={'pages':{'S1':'language'},'binary_hash':'frozen','version':'Yukon','run_id':'test'}
        def completion(argv,wd,**kwargs):
            (wd/'tools.jsonl').write_text(json.dumps({'protocol':'initialize'})+'\n')
            return 0,json.dumps({'type':'result','result':'done','usage':{'input_tokens':5,'output_tokens':2}}),''
        with patch('phase_b.call',side_effect=completion):
            rows=native_episode(Path('/unused'),'sonnet-5.5','ED-text',task,1,ctx)
        self.assertIsNone(rows[0]['model_error'])
        self.assertEqual(rows[0]['failure'],'tool_protocol')
        self.assertEqual(len(episodes(rows)),1)
        self.assertFalse(episodes(rows)[0]['final'])

    def test_actual_stdio_server_initialization_and_spec_are_complete(self):
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            cfg={'workdir':temp,'binary':'/unused','lang':'ptl','task':'t03_rle_encode',
                 'arm':'ED-text','edit':'text','spec':'complete spec '*500}
            config=Path(temp)/'config.json';config.write_text(json.dumps(cfg))
            requests=[{'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-06-18'}},
                {'jsonrpc':'2.0','id':2,'method':'tools/list'},
                {'jsonrpc':'2.0','id':3,'method':'tools/call','params':{'name':'ptl_spec','arguments':{}}}]
            run=subprocess.run([sys.executable,str(Path(__file__).with_name('phase_b_tools.py')),str(config)],
                input='\n'.join(map(json.dumps,requests))+'\n',capture_output=True,text=True,timeout=10)
            self.assertEqual(run.returncode,0,run.stderr)
            replies=[json.loads(line) for line in run.stdout.splitlines()]
            self.assertEqual(replies[0]['result']['protocolVersion'],'2025-06-18')
            self.assertEqual(len(replies[1]['result']['tools']),10)
            self.assertEqual(replies[2]['result']['structuredContent']['markdown'],cfg['spec'])

    def server(self,directory):
        return Server({'workdir':str(directory),'binary':'/potato','lang':'ptl','task':'t03_rle_encode',
                       'arm':'ED-text','edit':'text','spec':'long spec '*500})

    def test_actual_tool_server_enforces_five_runs(self):
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            server=self.server(Path(temp));server.invoke('ptl_write',{'code':'print(0)\n'})
            ev={'pass':False,'tests_passed':0,'tests_total':1,'feedback':'wrong'}
            with patch('phase_b_tools.evaluate',return_value=ev):
                for _ in range(5):server.invoke('ptl_run',{})
                with self.assertRaises(ValueError):server.invoke('ptl_run',{})
                with self.assertRaises(ValueError):server.invoke('ptl_edit',{'edits':[]})

    def test_initial_write_only_once_and_full_spec_is_available(self):
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            server=self.server(Path(temp))
            self.assertEqual(len(server.invoke('ptl_spec',{})['markdown']),5000)
            server.invoke('ptl_write',{'code':'print(0)\n'})
            with self.assertRaises(ValueError):server.invoke('ptl_write',{'code':'print(1)\n'})

    def test_other_file_selector_rejected_before_compiler_call(self):
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            server=self.server(Path(temp));server.invoke('ptl_write',{'code':'print(0)\n'})
            with self.assertRaises(ValueError):
                server.invoke('ptl_edit',{'edits':[{'replace_symbol':'other.ptl::fn f','with':'anything'}]})


class CheckpointTests(unittest.TestCase):
    def test_interrupted_repair_recovers_first_draft_without_generation(self):
        task=Task('checkpoint',Path('/task'),'task',{},[Test('01','','3\n')])
        code='let x = 1\nx += 2\nprint(x)\n'
        bad={'pass':False,'compile_ok':False,'check':{'ok':False,'diags':[]},
             'diagnostics':[],'tests_passed':0,'tests_total':1,'run_s':0.,'failure':'compile','feedback':'immutable'}
        good={**bad,'pass':True,'compile_ok':True,'failure':None}
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            directory=Path(temp)
            ctx={'pages':{'S1':'spec'},'version':'Yukon','binary_hash':'frozen','run_id':'run',
                 'dataset':'test','checkpoint_dir':directory}
            with patch('phase_b.model_complete',side_effect=[
                    (Completion('```ptl\n'+code+'```',10,20,0.),0),RuntimeError('interrupted')]),patch(
                    'phase_b.evaluate',return_value=bad):
                with self.assertRaisesRegex(RuntimeError,'interrupted'):
                    episode(Path('/potato'),'sonnet-5.5','S1',task,1,ctx)
            rows=json.loads(next(directory.glob('test-*.json')).read_text())['rows']
            self.assertEqual(rows[0]['code'],code);self.assertFalse(rows[0].get('episode_complete'))
            ctx['resume']={rows[0]['episode_key']:rows}
            with patch('phase_b.model_complete',return_value=(Completion('```ptl\nprint(3)\n```',5,6,0.),0)) as model,patch(
                    'phase_b.evaluate',return_value=good):
                repaired=episode(Path('/potato'),'sonnet-5.5','S1',task,1,ctx)
            self.assertEqual(model.call_count,1);self.assertIn(code.strip(),model.call_args.args[1])
            self.assertEqual(repaired[0]['attempt'],2);self.assertTrue(repaired[0]['pass'])


class FixAuditTests(unittest.TestCase):
    def test_fix_clears_own_occurrence_and_uses_public_parse_oracle(self):
        before={'ok':False,'diags':[
            {'code':'E107','sev':'error','msg':'first','fixes':[{'app':'machine',
                'edits':[{'at':'main.ptl:1:1-4','new':'var'}]}]},
            {'code':'E107','sev':'error','msg':'second','fixes':[]}]}
        after={'ok':False,'diags':[{'code':'E107','sev':'error','msg':'second','fixes':[]}]}
        with tempfile.TemporaryDirectory(dir=SCRATCH) as temp:
            source=Path(temp)/'original';source.mkdir();candidate=source/'main.ptl'
            candidate.write_text('let x = 1\n');wd=Path(temp)/'audit';wd.mkdir()
            with patch('phase_b_verify.potato',side_effect=[before,after]),patch(
                    'phase_b_verify.call',return_value=(0,'{}','')) as endpoint:
                result=audit_fixes(Path('/potato'),[candidate],wd)
            self.assertTrue(result['ok']);self.assertEqual(result['executable_fixes'],1)
            self.assertEqual(endpoint.call_args.args[0][1],'outline')
            self.assertEqual(candidate.read_text(),'let x = 1\n')


if __name__=='__main__': unittest.main()
