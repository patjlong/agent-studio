const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict'),{spawn}=require('node:child_process'),net=require('node:net');
const root=path.resolve(__dirname,'..');
const {chromium}=require('playwright-core');
const binary=process.env.HYBRID_BIN||path.join(root,'target/debug',process.platform==='win32'?'hybrid.exe':'hybrid');
const artifacts=process.env.HYBRID_TEST_ARTIFACTS||path.join(root,'evidence/ui-latest');fs.mkdirSync(artifacts,{recursive:true});
(async()=>{
 const directory=fs.mkdtempSync(path.join(os.tmpdir(),'hybrid-ui-'));
 const socket=net.createServer();await new Promise(r=>socket.listen(0,'127.0.0.1',r));const port=socket.address().port;await new Promise(r=>socket.close(r));
 const base='http://127.0.0.1:'+port,ui=path.resolve(process.argv[2]||path.join(root,'ui/index.html'));
 const server=spawn(binary,['serve','--state',directory,'--port',String(port),'--ui',ui],{stdio:'ignore',windowsHide:true});let browser;
 try{
  for(let i=0;i<50;i++){try{if((await fetch(base+'/health')).ok)break;}catch{}await new Promise(r=>setTimeout(r,100));}
  const token=JSON.parse(fs.readFileSync(path.join(directory,'tokens.json'))).client;
  const executablePath=process.env.CHROME_PATH;
  browser=await chromium.launch({headless:true,executablePath});const context=await browser.newContext({viewport:{width:1250,height:950}});const page=await context.newPage();await page.goto(base+'/#'+token);await page.locator('#app').waitFor({state:'visible'});
  async function offline(title){await context.setOffline(true);await page.locator('#title').fill(title);await page.locator('#prompt').fill('UI fixture; no workers attached.');await page.locator('#task button').click();await page.locator('#flush').waitFor({state:'visible'});await context.setOffline(false);}
  await offline('A saved request');await page.locator('#flush').click();await page.waitForFunction(()=>JSON.parse(localStorage.getItem('hybrid-outbox')).length===0);
  assert.equal(await page.locator('#notice').textContent(),'All saved requests submitted.');
  await page.locator('#jobs').getByText('A saved request',{exact:true}).waitFor();
  await page.screenshot({path:path.join(artifacts,'desktop.png'),fullPage:true});
  await offline('A conflicting request');const pending=await page.evaluate(()=>JSON.parse(localStorage.getItem('hybrid-outbox'))[0]);
  const accepted=await fetch(base+'/api/jobs',{method:'POST',headers:{Authorization:'Bearer '+token,'Content-Type':'application/json'},body:JSON.stringify({...pending,title:'Different immutable content'})});assert(accepted.ok);
  await page.locator('#flush').click();await page.waitForFunction(()=>document.getElementById('notice').textContent.includes('idempotency key already binds different content'));
  assert.equal(await page.evaluate(()=>JSON.parse(localStorage.getItem('hybrid-outbox')).length),1);
  const details=page.locator('#jobs details').first();await details.locator('summary').click();await page.waitForTimeout(5500);assert(await page.locator('#jobs details[open]').count()>0);
  await page.setViewportSize({width:390,height:844});await page.screenshot({path:path.join(artifacts,'mobile.png'),fullPage:true});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
  const result={passed:true,checks:['successful offline flush clears stale notice','failed flush preserves error and outbox','expanded result survives polling','responsive layout']};fs.writeFileSync(path.join(artifacts,'result.json'),JSON.stringify(result,null,2));console.log(JSON.stringify(result));
 }finally{if(browser)await browser.close();server.kill();await new Promise(r=>server.once('exit',r));const resolved=path.resolve(directory);if(path.dirname(resolved)!==path.resolve(os.tmpdir())||!path.basename(resolved).startsWith('hybrid-ui-'))throw Error('Refuse cleanup outside the isolated UI fixture');fs.rmSync(resolved,{recursive:true,force:true});}
})().catch(e=>{console.error(e.message);process.exit(1)});
