"""Exercise real HTTP, persistence, process execution and cancellation without a model."""
import concurrent.futures,json,os,socket,subprocess,sys,tempfile,time,urllib.request,urllib.error,uuid
from pathlib import Path
root=Path(__file__).resolve().parents[1]
artifacts = Path(os.environ.get('HYBRID_TEST_ARTIFACTS', root / 'evidence'))
artifacts.mkdir(parents=True, exist_ok=True)
binary=Path(sys.argv[1]).resolve() if len(sys.argv)>1 else root/'target/release'/('hybrid.exe' if os.name=='nt' else 'hybrid')
with tempfile.TemporaryDirectory(prefix='hybrid-test-') as td:
    state=Path(td);processes=[]
    sock=socket.socket();sock.bind(('127.0.0.1',0));port=sock.getsockname()[1];sock.close()
    base=f'http://127.0.0.1:{port}'
    def start():
        p=subprocess.Popen([str(binary),'serve','--state',str(state/'server'),'--port',str(port),'--ui',str(root/'ui/index.html')],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        processes.append(p)
        for _ in range(80):
            try:
                with urllib.request.urlopen(base+'/health',timeout=.2):return p
            except OSError:time.sleep(.1)
        raise AssertionError('Server did not start')
    def api(path,body=None,role='client'):
        req=urllib.request.Request(base+path,data=json.dumps(body).encode() if body is not None else None,headers={'Authorization':'Bearer '+tokens[role],'Content-Type':'application/json'})
        with urllib.request.urlopen(req,timeout=10) as r:return json.load(r)
    def rejected(fn,status):
        try:fn()
        except urllib.error.HTTPError as e:assert e.code==status,(e.code,status);return
        raise AssertionError('Expected rejection')
    def submit(title='fixture',runtime='fixture'):
        spec={'key':str(uuid.uuid4()),'title':title,'prompt':'Return the fixture marker.','runtime':runtime,'node':'test-node'}
        return api('/api/jobs',spec),spec
    try:
        server=start();tokens=json.loads((state/'server/tokens.json').read_text())
        assert 'jobs' in api('/api/status',role='observer')
        rejected(lambda:api('/api/jobs',{'key':'observer-job','title':'Forbidden','prompt':'No','runtime':'fixture'},role='observer'),401)
        rejected(lambda:api('/api/feedback',{'source':'observer','text':'No'},role='observer'),401)
        rejected(lambda:api('/api/status',role='worker'),401)
        rejected(lambda:api('/api/claim',{'worker':'w','node':'test-node','runtimes':['fixture'],'resource':'r'},role='client'),401)
        rejected(lambda:submit('Attempt to bypass improvement budget','improve'),403)
        j,spec=submit();assert api('/api/jobs',spec)['id']==j['id'];spec['prompt']='changed';rejected(lambda:api('/api/jobs',spec),409)
        assert api('/api/jobs/'+j['id'],role='observer')['id']==j['id']
        rejected(lambda:api('/api/jobs/'+j['id']+'/cancel',{},role='observer'),401)
        def claim(w):return api('/api/claim',{'worker':w,'node':'test-node','runtimes':['fixture'],'resource':'same-model'},role='worker')['job']
        with concurrent.futures.ThreadPoolExecutor(2) as pool:claims=list(pool.map(claim,['a','b']))
        assert sum(c is not None for c in claims)==1
        claimed=next(c for c in claims if c);api('/api/jobs/'+j['id']+'/cancel',{})
        rejected(lambda:api('/api/finish',{'id':j['id'],'lease':claimed['lease'],'output':'stale','error':None},role='worker'),409)
        queued,_=submit('Survive restart');server.terminate();server.wait(timeout=10)
        legacy={k:v for k,v in tokens.items() if k!='observer'};(state/'server/tokens.json').write_text(json.dumps(legacy))
        server=start();migrated=json.loads((state/'server/tokens.json').read_text());assert all(migrated[k]==v for k,v in legacy.items());assert len(migrated['observer'])>=32
        tokens=migrated;assert api('/api/jobs/'+queued['id'])['state']=='queued'
        fixture=state/'fixture.py';fixture.write_text("import sys,time,pathlib\nif 'slow' in pathlib.Path(sys.argv[1]).read_text():\n time.sleep(40)\n pathlib.Path(sys.argv[1]).with_name('unexpected-side-effect').write_text('late')\nprint('FIXTURE-OK')\n")
        config={'endpoint':base,'token':tokens['worker'],'worker':'real-process','node':'test-node','resource':'fixture-cpu','state':str(state/'worker'),'targets':{'fixture':{'program':sys.executable,'args':[str(fixture),'{prompt_file}'],'cwd':str(state),'env':{},'timeout_seconds':60}}}
        cfg=state/'worker.json';cfg.write_text(json.dumps(config))
        run=subprocess.run([str(binary),'worker','--config',str(cfg),'--once'],capture_output=True,text=True,timeout=30);assert run.returncode==0,run.stderr
        done=api('/api/jobs/'+queued['id']);assert done['state']=='completed' and done['output'].strip()=='FIXTURE-OK',done
        slow,_=submit('slow cancellation');p=subprocess.Popen([str(binary),'worker','--config',str(cfg),'--once'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL);processes.append(p)
        for _ in range(50):
            if api('/api/jobs/'+slow['id'])['state']=='running':break
            time.sleep(.1)
        api('/api/jobs/'+slow['id']+'/cancel',{});p.wait(timeout=25)
        assert not list((state/'worker').rglob('unexpected-side-effect'))
        assert api('/api/jobs/'+slow['id'])['state']=='cancelled'
        result={'passed':True,'checks':['role separation','observer cannot submit cancel or feedback','improvement submission bypass blocked','immutable idempotency','concurrent claim fencing','cancel rejects stale completion','restart preserves queue','observer credential migration preserves existing keys','real worker process result','cancel stops running process'],'platform':sys.platform}
        print(json.dumps(result));(artifacts / f'integration-{sys.platform}.json').write_text(json.dumps(result,indent=2))
    finally:
        for p in reversed(processes):
            if p.poll() is None:p.terminate();p.wait(timeout=10)
