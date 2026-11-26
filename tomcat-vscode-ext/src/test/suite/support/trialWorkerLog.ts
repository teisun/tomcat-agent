import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import assert from 'node:assert/strict';

/** Observe only the complete JSONL records appended for this child. A poll in the
 * middle of a UTF-8 character/record does not advance past the last newline. */
export class TrialWorkerLog {
  private offset = 0;
  private readonly file: string;
  readonly contexts: Ticket[] = [];
  private calls = new Map<string, string>();
  work: {callId:string; tool:string} | undefined;
  stopped?: {revision:number; head:string};
  completedHead?: string;

  constructor(home:string, readonly parent:string, readonly id:string, private readonly topic:RegExp) {
    assert.match(parent,/^[\w-]+$/);
    assert.ok(id.startsWith(parent+'-child-worker-')); assert.match(id,/^[\w-]+$/);
    this.file=path.join(home,'.tomcat','agents','main','subagent-sessions',id+'.jsonl');
  }
  async refresh() {
    const fd=await fs.open(this.file,'r').catch((err:NodeJS.ErrnoException)=>{if(err.code==='ENOENT')return null;throw err;});
    if(!fd)return;
    try {
      const size=(await fd.stat()).size; assert.ok(size>=this.offset,'Worker transcript was replaced/truncated');
      if(size===this.offset)return;
      // Worker records can include model output/tool results; do not copy them into trial logs.
      const buffer=Buffer.alloc(size-this.offset);const {bytesRead}=await fd.read(buffer,0,buffer.length,this.offset);
      const nl=buffer.subarray(0,bytesRead).lastIndexOf(10);if(nl<0)return;
      for(const line of buffer.toString('utf8',0,nl).split('\n'))if(line)this.consume(JSON.parse(line));
      this.offset+=nl+1;
    } finally {await fd.close();}
  }
  private consume(r:Row) {
    if(r.event==='subagent.transcript.meta') {assert.equal(r.parent_session_id,this.parent);assert.equal(r.child_session_id,this.id);assert.equal(r.subagent_type,'worker');}
    if(r.event==='worker.context') {
      const t=r.context;assert.ok(t);assert.equal(t.id,this.id);assert.equal(t.type,'worker');assert.match(t.baseCommit,/^[0-9a-f]{40}$/);
      this.contexts.push(t);this.work=undefined;this.calls.clear();this.completedHead=undefined;
    }
    if(r.event==='subagent.finished') {
      assert.equal(r.row?.id,this.id);
      const head=r.row?.state==='stopped'?r.headCommit:(r.report?JSON.parse(r.report).headCommit:undefined);
      if(r.row?.state==='stopped'||r.row?.state==='completed')assert.match(head,/^[0-9a-f]{40}$/);
      if(r.row?.state==='stopped')this.stopped={revision:r.row.revision,head};
      if(r.row?.state==='completed')this.completedHead=head;
    }
    const m=r.message;if(!m||!this.contexts.length)return;
    for(const call of m.tool_calls??[]) {
      const f=call.function;
      if(f&&['read','search_files','edit','write','hashline_edit'].includes(f.name)&&this.topic.test(f.arguments))this.calls.set(call.id,f.name);
    }
    if(m.role==='tool'&&!m.is_error&&m.tool_call_id&&this.calls.has(m.tool_call_id)&&m.content&&!this.work)
      this.work={callId:m.tool_call_id,tool:this.calls.get(m.tool_call_id)!};
  }
}
interface Ticket { id:string;type:string;repo:string;branch:string;worktreePath:string;baseCommit:string;name:string;description:string }
interface Row {event?:string;child_session_id?:string;parent_session_id?:string;subagent_type?:string;context?:Ticket;row?:{id:string;state:string;revision:number};headCommit?:string;report?:string|null;message?:{role:string;tool_call_id?:string;is_error?:boolean;content?:unknown;tool_calls?:{id:string;function?:{name:string;arguments:string}}[]}}
