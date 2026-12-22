class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.118"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.118/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "58fc8feb93907a4aa85bf2b33573df7e3e4c996292236536191f7856b0973e28"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.118/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "b906fe5ec227350ed73df15cca5129aa61947817ecace5af9281789e82aa5732"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.118/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ca11fa468b4a8b55421ccd940493e633b62f83e2d3812011387da1edcc76d09c"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.118/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a722e0ca041a89fb24e33d2bd35ed85aba73d38cb84a9c263f63dc64969444aa"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
