use crate::Client;
use rmpv::Value;

const FIND: &str = r#"
local wanted = vim.fn.fnamemodify(..., ':p')
for _, buffer in ipairs(vim.api.nvim_list_bufs()) do
  local name = vim.api.nvim_buf_get_name(buffer)
  if name ~= '' and vim.fn.fnamemodify(name, ':p') == wanted then
    return { buffer, vim.api.nvim_buf_get_lines(buffer, 0, -1, false), vim.bo[buffer].modified }
  end
end
return vim.NIL
"#;

const SAVE: &str = r#"
local buffer = ...
vim.api.nvim_buf_call(buffer, function() vim.cmd('silent write') end)
"#;

pub struct Buffer {
    pub handle: i64,
    pub lines: Vec<String>,
    pub modified: bool,
}

impl Buffer {
    pub fn find(client: &Client, path: &str) -> Result<Self, String> {
        let found = client.exec_lua(FIND, vec![path.into()])?;
        let Value::Array(parts) = found else {
            return Err(format!("{path} is not open in Neovim"));
        };
        let handle = parts.first().and_then(Value::as_i64).unwrap_or(0);
        let lines = match parts.get(1) {
            Some(Value::Array(lines)) => lines
                .iter()
                .map(|line| line.as_str().unwrap_or_default().to_owned())
                .collect(),
            _ => vec![],
        };
        let modified = parts.get(2).and_then(Value::as_bool).unwrap_or(false);
        Ok(Self {
            handle,
            lines,
            modified,
        })
    }

    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    pub fn save(&self, client: &Client) -> Result<(), String> {
        client
            .exec_lua(SAVE, vec![self.handle.into()])
            .map(|_| ())
    }

    pub fn replace_text(&self, client: &Client, text: &str) -> Result<(), String> {
        let new_lines: Vec<&str> = text
            .strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .collect();
        let prefix = self
            .lines
            .iter()
            .zip(&new_lines)
            .take_while(|(old, new)| old == new)
            .count();
        let suffix = self.lines[prefix..]
            .iter()
            .rev()
            .zip(new_lines[prefix..].iter().rev())
            .take_while(|(old, new)| old == new)
            .count();
        let old_end = self.lines.len() - suffix;
        let new_end = new_lines.len() - suffix;
        if prefix == old_end && prefix == new_end {
            return Ok(());
        }
        let replacement = new_lines[prefix..new_end]
            .iter()
            .map(|line| Value::from(*line))
            .collect();
        client
            .request(
                "nvim_buf_set_lines",
                vec![
                    self.handle.into(),
                    (prefix as i64).into(),
                    (old_end as i64).into(),
                    false.into(),
                    Value::Array(replacement),
                ],
            )
            .map(|_| ())
    }
}
