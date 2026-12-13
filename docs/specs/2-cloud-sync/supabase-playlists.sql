-- Deploy alongside supabase-mixer.sql. Named snapshots never replace an existing set.
begin;
create table if not exists public.drdj_named_sets (
    account uuid not null references auth.users(id) on delete cascade,
    name text not null check(octet_length(name) between 1 and 256),
    manifest jsonb not null check(jsonb_typeof(manifest)='object' and octet_length(manifest::text)<=32768),
    primary key(account,name)
);
alter table public.drdj_named_sets enable row level security;
revoke all on public.drdj_named_sets from public, anon, authenticated;

create or replace function public.drdj_named_set(p_name text,p_manifest jsonb default null)
returns jsonb language plpgsql security definer set search_path='' as $$
declare
    me uuid:=auth.uid();
    stored jsonb;
begin
    if me is null or p_name is null or p_name<>btrim(p_name) or octet_length(p_name) not between 1 and 256
        or p_name ~ '[[:cntrl:]]' then raise exception 'Invalid account or name'; end if;
    if p_manifest is not null then
        if jsonb_typeof(p_manifest)<>'object' or octet_length(p_manifest::text)>32768
            or p_manifest->>'name' is distinct from p_name or p_manifest->>'version' is distinct from '1'
            or jsonb_typeof(p_manifest->'entries') is distinct from 'array' then raise exception 'Invalid manifest'; end if;
        if jsonb_array_length(p_manifest->'entries') not between 1 and 2048 then raise exception 'Invalid entries'; end if;
        insert into public.drdj_named_sets(account,name,manifest) values(me,p_name,p_manifest)
            on conflict(account,name) do nothing;
    end if;
    select manifest into stored from public.drdj_named_sets where account=me and name=p_name;
    if not found then return null; end if;
    if p_manifest is not null and p_manifest<>stored then raise exception 'Set name already in use'; end if;
    return jsonb_build_object('account',me,'manifest',stored);
end $$;
revoke all on function public.drdj_named_set(text,jsonb) from public, anon;
grant execute on function public.drdj_named_set(text,jsonb) to authenticated;

create or replace function public.drdj_list_named_sets(p_after text default null)
returns jsonb language plpgsql security definer set search_path='' as $$
declare
    me uuid := auth.uid();
begin
    if me is null then raise exception 'Authentication required'; end if;
    if p_after is not null and octet_length(p_after)>256 then raise exception 'Invalid cursor'; end if;
    return jsonb_build_object('account', me, 'names', coalesce((
        select jsonb_agg(page.name order by page.name collate "C")
        from (
            select name from public.drdj_named_sets
            where account=me and (p_after is null or name collate "C">p_after collate "C")
            order by name collate "C" limit 33
        ) page
    ), '[]'::jsonb));
end $$;
revoke all on function public.drdj_list_named_sets(text) from public, anon;
grant execute on function public.drdj_list_named_sets(text) to authenticated;
commit;
