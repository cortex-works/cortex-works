function PlaceholderPage({
  title,
  description,
  icon,
}: {
  title: string;
  description: string;
  icon: React.ReactNode;
}) {
  return (
    <div className="flex flex-col items-center justify-center h-full min-h-[60vh] gap-4 animate-fade-in text-center px-6">
      <div className="w-14 h-14 rounded-xl bg-surface-2 border border-border flex items-center justify-center text-zinc-500">
        {icon}
      </div>
      <div>
        <h2 className="text-base font-semibold text-zinc-200">{title}</h2>
        <p className="text-[13px] text-zinc-500 mt-1 max-w-xs">{description}</p>
      </div>
      <span className="text-[11px] px-3 py-1 rounded-full border border-border text-zinc-600">
        Phase 2 — Coming Soon
      </span>
    </div>
  );
}

export default function ByDevicePage() {
  return (
    <PlaceholderPage
      title="By Device"
      description="View memory segmented by machine hostname. Supports multi-device and future team-network views."
      icon={
        <svg className="w-6 h-6" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
          <rect x="2" y="4" width="20" height="12" rx="2" />
          <path d="M8 20h8M12 16v4" strokeLinecap="round" />
        </svg>
      }
    />
  );
}
