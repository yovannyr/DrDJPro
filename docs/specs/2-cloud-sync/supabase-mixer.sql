-- Deploy to the project's Supabase database before enabling this provider.
begin;
create table if not exists public.drdj_mixer_settings (
    account uuid primary key references auth.users(id) on delete cascade,
    changed_ms bigint not null check (changed_ms > 0),
    device uuid not null,
    payload jsonb not null check (jsonb_typeof(payload) = 'object'
        and octet_length(payload::text) <= 16384)
);
alter table public.drdj_mixer_settings enable row level security;
revoke all on public.drdj_mixer_settings from public, anon, authenticated;

-- The account comes exclusively from the caller's verified Supabase session.
-- Serializing transactions per account also covers concurrent first inserts.
create or replace function public.drdj_sync_mixer(
    p_device uuid, p_changed_ms bigint default null, p_payload jsonb default null
) returns jsonb language plpgsql security definer set search_path = '' as $$
declare
    me uuid := auth.uid();
    current_row public.drdj_mixer_settings%rowtype;
begin
    if me is null or p_device is null then raise exception 'Authentication required'; end if;
    perform pg_advisory_xact_lock(hashtextextended(me::text,0));
    if (p_changed_ms is null) <> (p_payload is null) then raise exception 'Incomplete edit'; end if;
    if p_payload is not null then
        if p_changed_ms <= 0 or p_changed_ms > (extract(epoch from clock_timestamp())*1000)::bigint + 300000
            or jsonb_typeof(p_payload) <> 'object' or octet_length(p_payload::text)>16384
        then raise exception 'Invalid clock or settings'; end if;
        insert into public.drdj_mixer_settings as stored(account, changed_ms, device, payload)
            values(me,p_changed_ms,p_device,p_payload)
            on conflict(account) do update set changed_ms=excluded.changed_ms,device=excluded.device,payload=excluded.payload
            where (excluded.changed_ms,excluded.device)>(stored.changed_ms,stored.device);
    end if;
    select * into current_row from public.drdj_mixer_settings where account=me;
    if not found then return null; end if;
    if p_changed_ms=current_row.changed_ms and p_device=current_row.device and p_payload<>current_row.payload then
        raise exception 'Conflicting payload for an existing edit';
    end if;
    return jsonb_build_object('account',me,'device',current_row.device,'changed_ms',current_row.changed_ms,'payload',current_row.payload);
end $$;
revoke all on function public.drdj_sync_mixer(uuid,bigint,jsonb) from public, anon;
grant execute on function public.drdj_sync_mixer(uuid,bigint,jsonb) to authenticated;
commit;
