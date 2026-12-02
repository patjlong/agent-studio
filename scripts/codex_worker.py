"""Official subscription CLI; explicit read-only sandbox and no API fallback."""
import argparse,json,os,re,subprocess,sys,tomllib
from pathlib import Path
from agent_context import prepare_request
from harness_verdict import configure_stdio
configure_stdio()
p=argparse.ArgumentParser();p.add_argument('--request',required=True);p.add_argument('--model',default='gpt-6-sol');a=p.parse_args()
request=Path(a.request);answer=request.with_name('codex-answer.txt')
prepared=prepare_request(request)
env={k:v for k,v in os.environ.items() if k not in {'OPENAI_API_KEY','OPENAI_BASE_URL','OPENAI_ORG_ID','OPENAI_PROJECT_ID'}}
login=subprocess.run(['codex','login','status'],env=env,capture_output=True,text=True)
if login.returncode or 'ChatGPT' not in login.stdout+login.stderr:raise RuntimeError('This worker requires the existing ChatGPT subscription login')
settings_path=Path(env.get('CODEX_HOME',str(Path.home()/'.codex')))/'config.toml'
settings=tomllib.loads(settings_path.read_text()) if settings_path.exists() else {}
overrides=['-c','notify=[]']
for name in settings.get('mcp_servers',{}):
    if not re.fullmatch(r'[A-Za-z0-9_-]+',name):raise RuntimeError('MCP entry needs an explicit isolated CLI configuration')
    overrides+=['-c','mcp_servers.'+name+'.enabled=false']
run=subprocess.run(['codex','exec',*overrides,'--sandbox','read-only','--skip-git-repo-check','--model',a.model,'--output-last-message',str(answer),'-'],env=env,input=prepared.read_bytes(),stdout=sys.stderr,stderr=sys.stderr)
if run.returncode:sys.exit(run.returncode)
if not answer.exists():raise RuntimeError('Codex returned no final answer artifact')
print(answer.read_text(encoding='utf-8'))
