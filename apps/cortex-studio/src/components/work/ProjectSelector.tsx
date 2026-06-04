import type { WorkProject } from "../../types/work";

interface ProjectSelectorProps {
  projects: WorkProject[];
  value: string | null;
  onChange: (projectId: string) => void;
  disabled?: boolean;
}

export default function ProjectSelector({ projects, value, onChange, disabled }: ProjectSelectorProps) {
  return (
    <div className="inline-flex items-center gap-2">
      <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Project</span>
      <div className="relative">
        <select
          data-testid="work-project-selector"
          value={value ?? ""}
          disabled={disabled}
          onChange={(event) => onChange(event.target.value)}
          className="appearance-none pl-3 pr-7 py-1.5 rounded-lg border border-border bg-surface-2 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 hover:border-zinc-600 transition-colors min-w-[180px]"
        >
          {projects.length === 0 && <option value="">No projects</option>}
          {projects.map((project) => (
            <option key={project.id} value={project.id}>
              {project.key} · {project.name}
            </option>
          ))}
        </select>
        <svg
          className="w-3 h-3 text-zinc-500 absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
        >
          <path d="M4 6l4 4 4-4" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </div>
    </div>
  );
}
