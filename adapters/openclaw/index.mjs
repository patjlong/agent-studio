import {readFile} from 'node:fs/promises';
export async function request(clientFile,args){
  const config=JSON.parse(await readFile(clientFile,'utf8'));
  const url=new URL(config.endpoint);
  if(url.protocol!=='http:'||!['127.0.0.1','localhost','[::1]'].includes(url.hostname))throw new Error('Hybrid pilot requires loopback through SSH');
  let path='/api/status',body;
  switch(args.action){
    case 'status':break;
    case 'submit':
      if(!args.key)throw new Error('Supply a stable key for the exact task');
      path='/api/jobs';body={key:args.key,title:args.title,prompt:args.prompt,runtime:args.runtime,node:args.node||null};break;
    case 'get':case 'cancel':
      if(!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(args.id||''))throw new Error('Invalid task ID');
      path='/api/jobs/'+args.id;if(args.action==='cancel'){path+='/cancel';body={};}break;
    case 'feedback':path='/api/feedback';body={source:'openclaw:'+args.key,text:args.text};break;
    default:throw new Error('Unknown action');
  }
  const response=await fetch(config.endpoint.replace(/\/$/,'')+path,{method:body?'POST':'GET',headers:{Authorization:'Bearer '+config.token,'Content-Type':'application/json'},body:body?JSON.stringify(body):undefined,signal:AbortSignal.timeout(10000)});
  const result=await response.json();if(!response.ok)throw new Error(result.error||String(response.status));
  if(args.action==='status'){
    result.jobs=result.jobs.slice(0,20).map(j=>({id:j.id,title:j.spec.title,runtime:j.spec.runtime,state:j.state,worker:j.worker}));
    result.feedback=result.feedback.slice(0,10).map(f=>({id:f.id,state:f.state}));
  }
  return result;
}
export default {
  id:'hybrid-stack',name:'Hybrid Stack',
  register(api){
    const restricted=Boolean(process.env.HYBRID_CLIENT_FILE);
    api.registerTool({name:'hybrid_tasks',description:restricted?'Inspect shared jobs and device status. This worker has read-only access.':'Submit, inspect or cancel durable shared jobs across both devices and harnesses, or record feedback. Reuse the identical key on submission retries. A queued job is not completed. Never replay a needs_review job without checking prior effects.',
      parameters:{type:'object',properties:{action:{type:'string',enum:restricted?['status','get']:['status','submit','get','cancel','feedback']},id:{type:'string'},key:{type:'string'},title:{type:'string'},prompt:{type:'string'},runtime:{type:'string'},node:{type:'string'},text:{type:'string'}},required:['action'],additionalProperties:false},
      async execute(_id,args){try{if(restricted&&!['status','get'].includes(args.action))throw new Error('This worker can inspect jobs only; delegate from the operator TUI or dashboard');const result=await request(process.env.HYBRID_CLIENT_FILE||api.pluginConfig.clientFile,args);return {content:[{type:'text',text:JSON.stringify(result)}],details:result};}catch(error){return {content:[{type:'text',text:JSON.stringify({error:error.message})}],isError:true};}}
    });
  }
};
