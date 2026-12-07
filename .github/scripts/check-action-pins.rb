# Every action and reusable workflow from outside is named by a full commit SHA (40 hex digits), with its version in a
# comment beside it: `uses: actions/checkout@<sha> # v4.4.0`. A tag or a branch can be moved to other code by whoever
# owns that repository; a commit cannot. `./.github/…` (this repository's own) stays as it is.
#   ruby .github/scripts/check-action-pins.rb [folder …]   exit 1 and one line for each `uses` that is not pinned
# Looks at .github/workflows, .github/actions and docs/ci-examples unless folders are given (the test gives its own).
#
# The examples of docs/ci-examples also name the same commit and version as the workflows of .github/workflows do for
# the same action, and the workflows name one commit for it. Dependabot moves the workflows and does not read the
# examples, so its pull request stays red here until the examples are moved too. (Not compared with the composite action: Dependabot may move that one in another
# pull request. An action only the examples use has nothing to be compared with.)
#   … --examples=<folder> --workflows=<folder>   the two folders of that comparison (the test gives its own)
#
# Each file is read as YAML, so the spelling does not matter (`"uses": …`, `{ uses: … }`, an anchor used again). The
# places looked at are the ones GitHub reads: a job's `uses` (a reusable workflow) and each step's `uses`, in a
# workflow (`jobs`) and in a composite action (`runs.steps`). A file that is not YAML, or has neither `jobs` nor
# `runs`, is reported too: nothing in these folders is left unread.
#
# The pins are moved by Dependabot (.github/dependabot.yml). By hand:
# `git ls-remote https://github.com/<owner>/<repo> 'refs/tags/v4*'`, take the commit of the release (the line that
# ends in ^{} for an annotated tag), and write it with the version in the comment.
# Needs only Ruby's standard library (GitHub's runners have Ruby).
require "yaml"

Dir.chdir(File.expand_path("../..", __dir__))
options, folders = ARGV.partition { |argument| argument.start_with?("--") }
examples = options.map { |option| option[/\A--examples=(.+)\z/, 1] }.compact.first
workflows = options.map { |option| option[/\A--workflows=(.+)\z/, 1] }.compact.first
if folders.empty? && options.empty?
  folders = %w[.github/workflows .github/actions docs/ci-examples]
  examples = "docs/ci-examples"
  workflows = ".github/workflows"
end
folders |= [examples, workflows].compact
PINNED = %r{\A[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}\z}
VERSION = /#\s*(v\d+(\.\d+)*)/

# The node an alias points to (the node itself otherwise)
def real(node, anchors)
  node.is_a?(Psych::Nodes::Alias) ? anchors[node.anchor] : node
end

# The pairs of a mapping as [key text, value node]; a merge key (`<<`) brings in the pairs of what it names
def pairs(node, anchors)
  node = real(node, anchors)
  return [] unless node.is_a?(Psych::Nodes::Mapping)
  node.children.each_slice(2).flat_map do |key, value|
    key = real(key, anchors)
    next [] unless key.is_a?(Psych::Nodes::Scalar)
    if key.value == "<<" && !key.quoted
      merged = real(value, anchors)
      sources = merged.is_a?(Psych::Nodes::Sequence) ? merged.children : [merged]
      sources.flat_map { |source| pairs(source, anchors) }
    else
      [[key.value, value]]
    end
  end
end

def value_of(node, name, anchors)
  pairs(node, anchors).select { |key, _| key == name }.map { |_, value| value }
end

def items(node, anchors)
  node = real(node, anchors)
  node.is_a?(Psych::Nodes::Sequence) ? node.children : []
end

# Every `uses` value GitHub would read in this document
def uses_of(root, anchors)
  found = []
  steps = lambda do |holder|
    value_of(holder, "steps", anchors).each do |list|
      items(list, anchors).each { |step| found.concat(value_of(step, "uses", anchors)) }
    end
  end
  value_of(root, "jobs", anchors).each do |jobs|
    pairs(jobs, anchors).each do |_, job|
      found.concat(value_of(job, "uses", anchors))
      steps.call(job)
    end
  end
  value_of(root, "runs", anchors).each { |runs| steps.call(runs) }
  found
end

bad = []
pins = []
count = 0
files = folders.flat_map { |folder| Dir.glob(File.join(folder, "**", "*.{yml,yaml}")) }.sort.uniq
files.each do |file|
  text = File.read(file)
  lines = text.lines
  begin
    stream = Psych.parse_stream(text, filename: file)
  rescue Psych::SyntaxError => error
    bad << "#{file}:#{error.line}: not read as YAML (#{error.problem})"
    next
  end
  anchors = {}
  stream.each { |node| anchors[node.anchor] = node if !node.is_a?(Psych::Nodes::Alias) && node.respond_to?(:anchor) && node.anchor }
  stream.children.each do |document|
    root = document.children.first
    names = pairs(root, anchors).map(&:first)
    unless names.include?("jobs") || names.include?("runs")
      bad << "#{file}:1: neither a workflow (jobs) nor an action (runs), so its uses were not looked at"
      next
    end
    seen = {}
    uses_of(root, anchors).each do |node|
      node = real(node, anchors)
      next if seen[node.object_id]
      seen[node.object_id] = true
      at = "#{file}:#{node.start_line + 1}"
      unless node.is_a?(Psych::Nodes::Scalar)
        bad << "#{at}: uses is not a single value"
        next
      end
      target = node.value.strip
      next if target.start_with?("./")
      count += 1
      version = (lines[node.start_line] || "").partition(target).last[VERSION, 1]
      if !target.match?(PINNED)
        bad << "#{at}: #{target} is not pinned to a full commit SHA"
      elsif version.nil?
        bad << "#{at}: #{target} has no version in a comment beside it (# v4.4.0)"
      else
        action, commit = target.split("@")
        pins << { file: file, at: at, action: action, pin: "#{commit} # #{version}" }
      end
    end
  end
end

# The examples against the workflows
if examples && workflows
  inside = ->(pin, folder) { pin[:file].start_with?(File.join(folder, "")) }
  moved = pins.select { |pin| inside.call(pin, workflows) }.group_by { |pin| pin[:action] }
  pins.select { |pin| inside.call(pin, examples) }.each do |pin|
    wanted = (moved[pin[:action]] || []).map { |other| other[:pin] }.uniq
    next if wanted.length != 1 || wanted.include?(pin[:pin])
    bad << "#{pin[:at]}: #{pin[:action]} is at #{pin[:pin]} here and at #{wanted.first} in #{workflows}: write the same in the example"
  end
  # An action the examples use is at one commit in the workflows: with two, an example left at the older one would
  # still be the same as one of them
  used = pins.select { |pin| inside.call(pin, examples) }.map { |pin| pin[:action] }.uniq
  moved.slice(*used).each do |action, places|
    kinds = places.group_by { |place| place[:pin] }
    next if kinds.length == 1
    kinds.each { |pin, same| bad << "#{same.first[:at]}: #{action} is at #{pin} here and at another commit or version elsewhere in #{workflows}: write one in all of them" }
  end
end

puts bad
puts "action pins: #{count} uses of an action from outside in #{files.length} files, all pinned to a commit" if bad.empty?
exit(bad.empty? ? 0 : 1)
