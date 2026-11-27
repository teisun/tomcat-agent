import {it,expect} from 'vitest';
import {mkdtemp, mkdir, writeFile, rm, realpath, symlink, readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {requestEvidence, evidenceReply} from './suite/support/trialEvidenceHandoff';

it('keeps the question open and submits only existing evidence paths for this request and HEAD',async()=>{
  const dir=await realpath(await mkdtemp(join(tmpdir(),'trial-evidence-')));
  try {
    const repo=join(dir,'repo'), head='a'.repeat(40), rel='.agents/acceptance/screen.txt';
    await mkdir(join(repo,'.agents/acceptance'),{recursive:true});
    const req=await requestEvidence(dir,{session:'parent',questionId:'terminal-evidence',repo,head},'Share results?');
    expect(JSON.parse(await readFile(join(dir,'operator-requests.jsonl'),'utf8')).token).toBe(req.token);
    expect(await evidenceReply(dir,req,()=>{throw Error('unneeded git call');})).toBeUndefined();
    const file=join(dir,`reply-${req.token}.json`);
    const save=(fields:object)=>writeFile(file,JSON.stringify({...req,files:[rel],...fields}));
    await save({session:'other'});await expect(evidenceReply(dir,req,()=>head)).rejects.toThrow(/Stale/);
    await save({});await expect(evidenceReply(dir,req,()=> 'b'.repeat(40))).rejects.toThrow(/HEAD/);
    await expect(evidenceReply(dir,req,()=>head)).rejects.toThrow(/ENOENT/);
    await save({files:['.agents/acceptance/../../sensitive']});await expect(evidenceReply(dir,req,()=>head)).rejects.toThrow(/Invalid evidence path/);
    const escape='.agents/acceptance/link';await symlink(file,join(repo,escape));await save({files:[escape]});await expect(evidenceReply(dir,req,()=>head)).rejects.toThrow(/symlinks/);
    await writeFile(join(repo,rel),'');await save({});await expect(evidenceReply(dir,req,()=>head)).rejects.toThrow(/empty/);
    await writeFile(join(repo,rel),'observation, not automatically a pass');const reply=await evidenceReply(dir,req,()=>head);
    expect(reply).toContain(head);expect(reply).toContain(rel);expect(reply).not.toContain('observation, not automatically a pass');
  } finally {await rm(dir,{recursive:true,force:true});}
});
