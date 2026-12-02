"""Run the real Hermes loop while keeping diagnostics out of the user result."""
import argparse, contextlib, inspect, json, os, sys
from pathlib import Path
from harness_verdict import configure_stdio, finish
from agent_context import prepare_request
configure_stdio()
p=argparse.ArgumentParser();p.add_argument('--repo',required=True);p.add_argument('--provider',required=True);p.add_argument('--model',required=True);p.add_argument('--request',required=True);a=p.parse_args()
prepared=prepare_request(a.request)
os.environ['HYBRID_TOOL_RECEIPT']=str(Path(a.request).resolve().with_name('tool-receipts.jsonl'))
sys.path.insert(0,a.repo);sys._hermes_pin_default_home=True
with contextlib.redirect_stdout(sys.stderr):
    import hermes_bootstrap
    from run_agent import AIAgent
    options=dict(provider=a.provider,model=a.model,enabled_toolsets=['hybrid'],max_iterations=8,max_tokens=(2048 if os.environ.get('HYBRID_EXECUTION_FILE') else 1024),
        reasoning_config={'enabled':False},quiet_mode=True,skip_background_review=True,load_soul_identity=False,
        skip_context_files=True,skip_memory=True,
        fallback_model=[],run_budget_seconds=180)
    # The pinned Mac Hermes version uses the process cwd; newer Windows Hermes also accepts it explicitly.
    if 'cwd' in inspect.signature(AIAgent).parameters: options['cwd']=os.getcwd()
    agent=AIAgent(**options)
    try: result=agent.run_conversation(prepared.read_bytes().decode('utf-8'))
    finally: agent.close()
sys.exit(finish(result,a.request))
