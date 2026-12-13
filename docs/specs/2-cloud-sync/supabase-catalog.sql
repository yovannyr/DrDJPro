-- Install alongside supabase-mixer.sql. Clients cannot read or write tables directly.
begin;
create sequence if not exists public.drdj_revision;
create table if not exists public.drdj_documents (
  owner uuid not null references auth.users(id) on delete cascade,
  category text not null,
  item text not null check (item ~ '^[0-9a-f]{64}$'),
  device uuid not null,
  changed_ms bigint not null check (changed_ms > 0),
  revision bigint not null,
  payload text not null check (octet_length(payload) between 1 and 196608),
  primary key (owner, category, item)
);
-- The original table used PostgreSQL's default name for this check.
alter table public.drdj_documents drop constraint if exists drdj_documents_category_check;
alter table public.drdj_documents add constraint drdj_documents_category_check
  check (category in ('library','cues','grids','playlists','preferences','layout','settings'));
create unique index if not exists drdj_changes on public.drdj_documents(owner,category,revision);
alter table public.drdj_documents enable row level security;
revoke all on public.drdj_documents from public, anon, authenticated;
revoke all on sequence public.drdj_revision from public, anon, authenticated;

-- Push returns the winning version for every submitted key. A pull is a separate
-- request so a failed acknowledgement can never advance the download cursor.
create or replace function public.drdj_sync_documents(
  p_category text, p_device uuid, p_after bigint, p_changes jsonb
) returns jsonb language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  entry record;
  winner public.drdj_documents%rowtype;
  rows_out jsonb := '[]'::jsonb;
  ceiling bigint := floor(extract(epoch from clock_timestamp()) * 1000) + 300000;
begin
  if uid is null or p_device is null or p_category is null or
     p_category not in ('library','cues','grids','playlists','preferences','layout','settings') or
     p_after is null or p_after < 0 or p_changes is null or
     jsonb_typeof(p_changes) <> 'array' or jsonb_array_length(p_changes) > 16 or
     octet_length(p_changes::text) > 524288 then
    raise exception 'Invalid sync request';
  end if;
  -- Serialize writers before assigning sequence numbers, including concurrent devices.
  perform pg_advisory_xact_lock(hashtextextended(uid::text || p_category, 0));
  if jsonb_array_length(p_changes) = 0 then
    for winner in select * from public.drdj_documents
      where owner=uid and category=p_category and revision>p_after order by revision limit 32
    loop
      rows_out := rows_out || jsonb_build_array(to_jsonb(winner) - 'owner' - 'category');
      exit when octet_length(rows_out::text) >= 262144;
    end loop;
  else
    for entry in select * from jsonb_to_recordset(p_changes)
      as x(item text, payload text, changed_ms bigint, seed boolean, base_revision bigint)
    loop
      if entry.changed_ms > ceiling or entry.seed is null then
        raise exception 'Invalid sync clock or seed';
      end if;
      insert into public.drdj_documents as d(owner,category,item,device,changed_ms,revision,payload)
        values(uid,p_category,entry.item,p_device,entry.changed_ms,nextval('public.drdj_revision'),entry.payload)
      on conflict (owner,category,item) do update set
        device=excluded.device, changed_ms=excluded.changed_ms,
        revision=excluded.revision, payload=excluded.payload
      -- A stale edit cannot resurrect a removed item. Re-creation requires
      -- prior receipt of the deletion. A null grid is a normal grid change.
      where not entry.seed and (
        (p_category in ('playlists','library') and excluded.payload='null' and d.payload <> 'null')
        or ((excluded.changed_ms,excluded.device) > (d.changed_ms,d.device)
          and (p_category not in ('playlists','library') or d.payload <> 'null'
               or excluded.payload='null' or entry.base_revision=d.revision))
      );
      select * into strict winner from public.drdj_documents
        where owner=uid and category=p_category and item=entry.item;
      rows_out := rows_out || jsonb_build_array(to_jsonb(winner) - 'owner' - 'category');
    end loop;
  end if;
  return jsonb_build_object('account',uid,'category',p_category,'documents',rows_out);
end;
$$;
revoke all on function public.drdj_sync_documents(text,uuid,bigint,jsonb) from public, anon;
grant execute on function public.drdj_sync_documents(text,uuid,bigint,jsonb) to authenticated;
commit;
