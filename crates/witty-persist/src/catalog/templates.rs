//! Profile references and split structure only. No live terminal or command fields.
use super::{Index, JsonWorkspaceCatalog};
use serde::{Deserialize, Serialize};
use witty_core::{SplitDir, StoreError, TemplateNode, valid_template_shape};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Node {
    Pane {
        #[serde(default)]
        layer: Option<crate::layouts::LayerDto>,
        profile: Option<String>,
        folder: Option<String>,
        activity: bool,
    },
    Split {
        down: bool,
        ratio: f32,
    },
}

impl From<Node> for TemplateNode {
    fn from(node: Node) -> Self {
        match node {
            Node::Pane {
                layer,
                profile,
                folder,
                activity,
            } => Self::Pane {
                layer: layer.map(Into::into),
                profile,
                folder,
                activity,
            },
            Node::Split { down, ratio } => Self::Split {
                dir: if down {
                    SplitDir::Down
                } else {
                    SplitDir::Right
                },
                ratio,
            },
        }
    }
}

impl From<TemplateNode> for Node {
    fn from(node: TemplateNode) -> Self {
        match node {
            TemplateNode::Pane {
                layer,
                profile,
                folder,
                activity,
            } => Self::Pane {
                layer: layer.map(Into::into),
                profile,
                folder,
                activity,
            },
            TemplateNode::Split { dir, ratio } => Self::Split {
                down: dir == SplitDir::Down,
                ratio,
            },
        }
    }
}

impl JsonWorkspaceCatalog {
    pub(super) fn save_layout(
        &self,
        name: String,
        nodes: Vec<TemplateNode>,
    ) -> Result<Index, StoreError> {
        let error = |message| {
            crate::atomic::io_err(
                "save layout",
                self.file.path(),
                std::io::Error::other(message),
            )
        };
        if name.trim().is_empty()
            || name.chars().any(char::is_control)
            || name.chars().count() > witty_core::MAX_WORKSPACE_NAME
            || !valid_template_shape(nodes.iter().map(|n| match n {
                TemplateNode::Split { ratio, .. } => Some(*ratio),
                TemplateNode::Pane { .. } => None,
            }))
        {
            return Err(error("Choose a valid name and layout."));
        }
        let _held = self.lock()?;
        let mut index = self.file.load()?.unwrap_or_default();
        if index.layouts.contains_key(&name) {
            return Err(error("A layout already has this name."));
        }
        index
            .layouts
            .insert(name, nodes.into_iter().map(Into::into).collect());
        self.file.save(&index)?;
        Ok(index)
    }
}
